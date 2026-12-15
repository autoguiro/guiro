// guiro in-process probe for Qt 5 applications (docs/plan/contracts.md §9).
//
// Loaded with LD_PRELOAD (on macOS DYLD_INSERT_LIBRARIES, batch 14) into an
// application that ships its own Qt (for example one built without the AT-SPI
// bridge); on Windows guiro loads it into the suspended process with
// LoadLibraryW (batch 12). It registers the startup hook that Qt 5 exposes for
// tools such as GammaRay (qtHookData[QHooks::Startup]), then serves the
// application's object tree over a local socket —
// $XDG_RUNTIME_DIR/guiro/qt5-<pid>.sock (else <temp>/guiro-<uid>/, as
// guiro_core::run_dir), on Windows the named pipe \\.\pipe\guiro-qt5-<pid> — one JSON request and one JSON reply per line:
//   {"cmd":"hello"}                          toolkit, Qt version, pid, app
//   {"cmd":"tree","depth":N?}                windows, QWidget and QQuickItem trees
//   {"cmd":"act","id":…,"action":…}          invoke | focus | set_value | toggle
//   {"cmd":"key","id"?:…,"chord":"ctrl+a"}   QKeyEvent press/release
//   {"cmd":"type","id"?:…,"text":"…"}        one QKeyEvent pair per character
//
// JSON is written and read by hand, into a QString: QJsonObject changed its
// layout between 5.x releases (5.15 inlines CBOR code), so a probe that used it
// had to be built for the exact minor version of the target. Only classes whose
// layout Qt 5 keeps stable are used (QString, QByteArray, QList, QHash,
// QPointer, QVariant), and public API only.
//
// Actions are checked first (`enabled` and `visible`, else `disabled`) and run
// from the event loop after the reply: a click that opens a modal dialog must
// not block the reply until the dialog closes.

#include <QtCore/QCoreApplication>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QHash>
#include <QtCore/QMetaObject>
#include <QtCore/QMetaProperty>
#include <QtCore/QPointer>
#include <QtCore/QStringList>
#include <QtCore/QTimer>
#include <QtCore/QVariant>
#include <QtGui/QAccessible>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QWindow>
#include <QtNetwork/QLocalServer>
#include <QtNetwork/QLocalSocket>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickWindow>
#include <QtWidgets/QApplication>
#include <QtWidgets/QWidget>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#ifndef Q_OS_WIN
#include <sys/stat.h>
#include <unistd.h>
#endif

// Defined in QtCore (qhooks_p.h). On Windows it is imported from Qt5Core.dll
// (MSVC mangles the name from this declaration, the same as Qt's own).
#ifdef Q_OS_WIN
extern Q_DECL_IMPORT quintptr qtHookData[];
#else
extern quintptr qtHookData[];
#endif

namespace {

// Indices from qhooks_p.h, stable across Qt 5.4+.
const int kHookDataSize = 1;
const int kStartupHook = 5;
const int kProtocol = 1;
const int kMaxDepth = 256;

using StartupCallback = void (*)();
StartupCallback g_previousStartup = nullptr;

QHash<QString, QPointer<QObject>> g_ids;
// The focused object of this tree request; only when a window of the
// application has the focus (otherwise the focus is in another application).
QObject *g_focus = nullptr;

// ---------------------------------------------------------------- JSON out

class Json
{
public:
    void beginObject() { value(); text += QLatin1Char('{'); first.push_back(true); }
    void endObject() { text += QLatin1Char('}'); first.pop_back(); }
    void beginArray() { value(); text += QLatin1Char('['); first.push_back(true); }
    void endArray() { text += QLatin1Char(']'); first.pop_back(); }

    void key(const char *name)
    {
        value();
        quote(QLatin1String(name));
        text += QLatin1Char(':');
        afterKey = true;
    }

    void str(const QString &v) { value(); quote(v); }
    void num(qint64 v) { value(); text += QString::number(v); }
    void real(double v) { value(); text += QString::number(v, 'g', 15); }
    void boolean(bool v) { value(); text += v ? QLatin1String("true") : QLatin1String("false"); }

    void rect(const QRect &r)
    {
        beginObject();
        key("x"); num(r.x());
        key("y"); num(r.y());
        key("w"); num(r.width());
        key("h"); num(r.height());
        endObject();
    }

    QByteArray utf8() const { return text.toUtf8(); }

private:
    // Separator before a value: none right after a key or as the first
    // element of an object or array.
    void value()
    {
        if (afterKey) {
            afterKey = false;
            return;
        }
        if (first.empty())
            return;
        if (!first.back())
            text += QLatin1Char(',');
        first.back() = false;
    }

    void quote(const QString &v)
    {
        text += QLatin1Char('"');
        for (const QChar c : v) {
            const ushort u = c.unicode();
            if (u == '"')
                text += QLatin1String("\\\"");
            else if (u == '\\')
                text += QLatin1String("\\\\");
            else if (u == '\n')
                text += QLatin1String("\\n");
            else if (u == '\r')
                text += QLatin1String("\\r");
            else if (u == '\t')
                text += QLatin1String("\\t");
            else if (u < 0x20)
                text += QString::fromLatin1("\\u%1").arg(u, 4, 16, QLatin1Char('0'));
            else
                text += c;
        }
        text += QLatin1Char('"');
    }

    QString text;
    std::vector<bool> first;
    bool afterKey = false;
};

// ----------------------------------------------------------------- JSON in

// A request is one flat object; values are strings, numbers or booleans.
// Every value is kept as text: numbers by their digits, booleans as true/false.
class Request
{
public:
    bool parse(const QString &line)
    {
        s = line;
        i = 0;
        ws();
        if (!eat('{'))
            return false;
        ws();
        if (eat('}'))
            return true;
        for (;;) {
            ws();
            QString k;
            if (!string(k))
                return false;
            ws();
            if (!eat(':'))
                return false;
            ws();
            QString v;
            if (peek() == '"') {
                if (!string(v))
                    return false;
            } else {
                const int start = i;
                while (i < s.size() && s[i] != QLatin1Char(',') && s[i] != QLatin1Char('}')
                       && !s[i].isSpace())
                    ++i;
                v = s.mid(start, i - start);
                if (v.isEmpty())
                    return false;
            }
            fields.insert(k, v);
            ws();
            if (eat(','))
                continue;
            return eat('}');
        }
    }

    QString value(const char *k) const { return fields.value(QLatin1String(k)); }
    bool has(const char *k) const { return fields.contains(QLatin1String(k)); }

private:
    ushort peek() const { return i < s.size() ? s[i].unicode() : 0; }
    bool eat(char c)
    {
        if (peek() != ushort(c))
            return false;
        ++i;
        return true;
    }
    void ws()
    {
        while (i < s.size() && s[i].isSpace())
            ++i;
    }
    bool string(QString &out)
    {
        if (!eat('"'))
            return false;
        while (i < s.size()) {
            const QChar c = s[i++];
            if (c == QLatin1Char('"'))
                return true;
            if (c != QLatin1Char('\\')) {
                out += c;
                continue;
            }
            if (i >= s.size())
                return false;
            const QChar e = s[i++];
            switch (e.unicode()) {
            case 'n': out += QLatin1Char('\n'); break;
            case 't': out += QLatin1Char('\t'); break;
            case 'r': out += QLatin1Char('\r'); break;
            case 'b': out += QLatin1Char('\b'); break;
            case 'f': out += QLatin1Char('\f'); break;
            case 'u': {
                if (i + 4 > s.size())
                    return false;
                bool ok = false;
                const ushort u = s.mid(i, 4).toUShort(&ok, 16);
                if (!ok)
                    return false;
                out += QChar(u); // surrogate halves pair up in the QString
                i += 4;
                break;
            }
            default: out += e; break; // \" \\ \/
            }
        }
        return false;
    }

    QString s;
    int i = 0;
    QHash<QString, QString> fields;
};

// ------------------------------------------------------------------- tree

QString idOf(QObject *o)
{
    const QString id = QStringLiteral("q") + QString::number(quintptr(o), 16);
    g_ids.insert(id, o);
    return id;
}

void states(Json &j, const QAccessible::State &s)
{
    j.beginArray();
    if (s.disabled) j.str(QStringLiteral("disabled"));
    if (s.invisible) j.str(QStringLiteral("invisible"));
    if (s.offscreen) j.str(QStringLiteral("offscreen"));
    if (s.focusable) j.str(QStringLiteral("focusable"));
    if (s.focused) j.str(QStringLiteral("focused"));
    if (s.checkable) j.str(QStringLiteral("checkable"));
    if (s.checked) j.str(QStringLiteral("checked"));
    if (s.checkStateMixed) j.str(QStringLiteral("mixed"));
    if (s.selectable) j.str(QStringLiteral("selectable"));
    if (s.selected) j.str(QStringLiteral("selected"));
    if (s.expandable) j.str(QStringLiteral("expandable"));
    if (s.expanded) j.str(QStringLiteral("expanded"));
    if (s.editable) j.str(QStringLiteral("editable"));
    if (s.readOnly) j.str(QStringLiteral("read_only"));
    if (s.modal) j.str(QStringLiteral("modal"));
    if (s.busy) j.str(QStringLiteral("busy"));
    if (s.defaultButton) j.str(QStringLiteral("default"));
    if (s.pressed) j.str(QStringLiteral("pressed"));
    if (s.passwordEdit) j.str(QStringLiteral("protected"));
    j.endArray();
}

QAccessibleInterface *accessible(QObject *o)
{
    QAccessibleInterface *a = QAccessible::queryAccessibleInterface(o);
    return a && a->isValid() ? a : nullptr;
}

void writeAccessible(Json &j, QObject *o)
{
    QAccessibleInterface *a = accessible(o);
    if (!a)
        return;
    j.key("acc");
    j.beginObject();
    j.key("role"); j.num(int(a->role()));
    j.key("name"); j.str(a->text(QAccessible::Name));
    const QString desc = a->text(QAccessible::Description);
    if (!desc.isEmpty()) { j.key("description"); j.str(desc); }
    const QString value = a->text(QAccessible::Value);
    if (!value.isEmpty()) { j.key("value"); j.str(value); }
    j.key("states"); states(j, a->state());
    j.key("actions");
    j.beginArray();
    if (QAccessibleActionInterface *act = a->actionInterface())
        for (const QString &name : act->actionNames())
            j.str(name);
    j.endArray();
    j.endObject();
}

const char *const kProps[] = {"text",   "title",        "windowTitle", "placeholderText",
                              "checked", "checkable",   "currentText", "currentIndex",
                              "value",   "readOnly",    "source",
                              "echoMode"};
const char *const kWritable[] = {"text", "value", "checked"};
const char *const kMethods[][2] = {{"click", "click()"},
                                   {"clicked", "clicked()"},
                                   {"toggle", "toggle()"}};

bool writable(QObject *o, const char *name)
{
    const QMetaObject *mo = o->metaObject();
    const int index = mo->indexOfProperty(name);
    return index >= 0 && mo->property(index).isWritable();
}

void writeProperties(Json &j, QObject *o)
{
    bool open = false;
    for (const char *name : kProps) {
        const QVariant v = o->property(name);
        if (!v.isValid() || !v.canConvert<QString>())
            continue;
        const QString text = v.toString();
        if (text.isEmpty())
            continue;
        if (!open) {
            j.key("props");
            j.beginObject();
            open = true;
        }
        j.key(name);
        j.str(text);
    }
    if (open)
        j.endObject();

    open = false;
    for (const char *name : kWritable) {
        if (!writable(o, name))
            continue;
        if (!open) {
            j.key("writable");
            j.beginArray();
            open = true;
        }
        j.str(QLatin1String(name));
    }
    if (open)
        j.endArray();

    open = false;
    for (const auto &method : kMethods) {
        if (o->metaObject()->indexOfMethod(method[1]) < 0)
            continue;
        if (!open) {
            j.key("methods");
            j.beginArray();
            open = true;
        }
        j.str(QLatin1String(method[0]));
    }
    if (open)
        j.endArray();
}

void writeCommon(Json &j, QObject *o, bool visible, bool enabled, const QRect &rect)
{
    j.key("id"); j.str(idOf(o));
    j.key("class"); j.str(QString::fromLatin1(o->metaObject()->className()));
    if (!o->objectName().isEmpty()) { j.key("objectName"); j.str(o->objectName()); }
    j.key("visible"); j.boolean(visible);
    j.key("enabled"); j.boolean(enabled);
    if (g_focus == o) { j.key("focused"); j.boolean(true); }
    j.key("rect"); j.rect(rect);
    writeProperties(j, o);
    writeAccessible(j, o);
}

void writeItem(Json &j, QQuickItem *it, int depth, int maxDepth)
{
    j.beginObject();
    const QPointF topLeft = it->mapToScene(QPointF(0, 0));
    writeCommon(j, it, it->isVisible(), it->isEnabled(),
                QRectF(topLeft, QSizeF(it->width(), it->height())).toRect());
    // Siblings are drawn and hit-tested by z, then by order (§9).
    if (it->z() != 0) { j.key("z"); j.real(it->z()); }
    const QList<QQuickItem *> children = it->childItems();
    if (!children.isEmpty()) {
        if (depth < maxDepth) {
            j.key("children");
            j.beginArray();
            for (QQuickItem *c : children)
                writeItem(j, c, depth + 1, maxDepth);
            j.endArray();
        } else {
            j.key("child_count"); j.num(children.size());
        }
    }
    j.endObject();
}

QList<QWidget *> childWidgets(QWidget *w)
{
    QList<QWidget *> out;
    for (QObject *c : w->children()) {
        QWidget *cw = c->isWidgetType() ? static_cast<QWidget *>(c) : nullptr;
        // A child window (dialog, menu) is a top-level window of its own.
        if (cw && !cw->isWindow())
            out.append(cw);
    }
    return out;
}

void writeWidget(Json &j, QWidget *w, QWidget *window, int depth, int maxDepth)
{
    j.beginObject();
    writeCommon(j, w, w->isVisible(), w->isEnabled(),
                QRect(w->mapTo(window, QPoint(0, 0)), w->size()));
    const QList<QWidget *> children = childWidgets(w);
    if (!children.isEmpty()) {
        if (depth < maxDepth) {
            j.key("children");
            j.beginArray();
            for (QWidget *c : children)
                writeWidget(j, c, window, depth + 1, maxDepth);
            j.endArray();
        } else {
            j.key("child_count"); j.num(children.size());
        }
    }
    j.endObject();
}

QWidget *widgetOf(QWindow *w)
{
    if (!qobject_cast<QApplication *>(QCoreApplication::instance()))
        return nullptr;
    for (QWidget *tw : QApplication::topLevelWidgets())
        if (tw->windowHandle() == w)
            return tw;
    return nullptr;
}

void writeHeader(Json &j)
{
    j.key("toolkit"); j.str(QStringLiteral("qt5"));
    j.key("version"); j.str(QString::fromLatin1(qVersion()));
    j.key("pid"); j.num(QCoreApplication::applicationPid());
    j.key("app"); j.str(QCoreApplication::applicationName());
    j.key("platform"); j.str(QGuiApplication::platformName());
    j.key("protocol"); j.num(kProtocol);
}

void tree(const Request &req, Json &j)
{
    int maxDepth = kMaxDepth;
    if (req.has("depth")) {
        bool ok = false;
        const int d = req.value("depth").toInt(&ok);
        if (ok && d >= 0)
            maxDepth = qMin(d, kMaxDepth);
    }
    // Ids of objects that died since the last tree are dropped here.
    for (auto it = g_ids.begin(); it != g_ids.end();) {
        if (it.value().isNull())
            it = g_ids.erase(it);
        else
            ++it;
    }
    g_focus = QGuiApplication::focusWindow() ? QGuiApplication::focusObject() : nullptr;

    j.beginObject();
    writeHeader(j);
    j.key("windows");
    j.beginArray();
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        j.beginObject();
        j.key("id"); j.str(idOf(w));
        j.key("class"); j.str(QString::fromLatin1(w->metaObject()->className()));
        j.key("title"); j.str(w->title());
        j.key("visible"); j.boolean(w->isVisible());
        j.key("active"); j.boolean(w->isActive());
        j.key("geometry"); j.rect(w->geometry());
        if (QQuickWindow *qw = qobject_cast<QQuickWindow *>(w)) {
            j.key("root");
            writeItem(j, qw->contentItem(), 1, maxDepth);
        } else if (QWidget *widget = widgetOf(w)) {
            j.key("root");
            writeWidget(j, widget, widget, 1, maxDepth);
        }
        j.endObject();
    }
    j.endArray();
    j.endObject();
    g_focus = nullptr;
}

// ----------------------------------------------------------------- actions

void error(Json &j, const char *code, const QString &message)
{
    j.beginObject();
    j.key("error"); j.str(QLatin1String(code));
    j.key("message"); j.str(message);
    j.endObject();
}

void ok(Json &j, const char *via)
{
    j.beginObject();
    j.key("ok"); j.boolean(true);
    j.key("via"); j.str(QLatin1String(via));
    j.endObject();
}

// Runs `f` from the event loop, after the reply has been written.
template <typename F>
void later(QObject *o, F f)
{
    QPointer<QObject> guard(o);
    QTimer::singleShot(0, QCoreApplication::instance(), [guard, f]() {
        if (guard)
            f(guard.data());
    });
}

QObject *lookup(const QString &id, Json &j)
{
    QObject *o = g_ids.value(id);
    if (!o)
        error(j, "stale", QStringLiteral("no live object with id ") + id
                              + QStringLiteral("; request a new tree"));
    return o;
}

// §4: an action on an element without `enabled` is `disabled`, never "ok".
bool usable(QObject *o, Json &j)
{
    bool visible = true;
    bool enabled = true;
    if (QQuickItem *it = qobject_cast<QQuickItem *>(o)) {
        visible = it->isVisible();
        enabled = it->isEnabled();
    } else if (o->isWidgetType()) {
        QWidget *w = static_cast<QWidget *>(o);
        visible = w->isVisible();
        enabled = w->isEnabled();
    } else if (QWindow *w = qobject_cast<QWindow *>(o)) {
        visible = w->isVisible();
    }
    if (!enabled)
        error(j, "disabled", QStringLiteral("the element is not enabled"));
    else if (!visible)
        error(j, "disabled", QStringLiteral("the element is not visible"));
    return enabled && visible;
}

bool hasAccessibleAction(QObject *o, const QString &name)
{
    QAccessibleInterface *a = accessible(o);
    return a && a->actionInterface() && a->actionInterface()->actionNames().contains(name);
}

void doAccessibleAction(QObject *o, const QString &name)
{
    if (QAccessibleInterface *a = accessible(o))
        if (QAccessibleActionInterface *act = a->actionInterface())
            act->doAction(name);
}

bool hasMethod(QObject *o, const char *signature)
{
    return o->metaObject()->indexOfMethod(signature) >= 0;
}

// A press and a release in the middle of the element, delivered inside the
// process: the widget itself, or the Quick window at scene coordinates.
bool syntheticClick(QObject *o)
{
    if (o->isWidgetType()) {
        later(o, [](QObject *t) {
            QWidget *w = static_cast<QWidget *>(t);
            const QPointF p(w->width() / 2.0, w->height() / 2.0);
            const QPointF g = w->mapToGlobal(p.toPoint());
            QCoreApplication::postEvent(w, new QMouseEvent(QEvent::MouseButtonPress, p, p, g,
                                                           Qt::LeftButton, Qt::LeftButton,
                                                           Qt::NoModifier));
            QCoreApplication::postEvent(w, new QMouseEvent(QEvent::MouseButtonRelease, p, p, g,
                                                           Qt::LeftButton, Qt::NoButton,
                                                           Qt::NoModifier));
        });
        return true;
    }
    QQuickItem *it = qobject_cast<QQuickItem *>(o);
    if (!it || !it->window())
        return false;
    later(o, [](QObject *t) {
        QQuickItem *it = static_cast<QQuickItem *>(t);
        QQuickWindow *w = it->window();
        if (!w)
            return;
        const QPointF p = it->mapToScene(QPointF(it->width() / 2, it->height() / 2));
        const QPointF g = w->mapToGlobal(p.toPoint());
        QCoreApplication::postEvent(w, new QMouseEvent(QEvent::MouseButtonPress, p, p, g,
                                                       Qt::LeftButton, Qt::LeftButton,
                                                       Qt::NoModifier));
        QCoreApplication::postEvent(w, new QMouseEvent(QEvent::MouseButtonRelease, p, p, g,
                                                       Qt::LeftButton, Qt::NoButton,
                                                       Qt::NoModifier));
    });
    return true;
}

void invoke(QObject *o, bool noFallback, Json &j)
{
    if (hasAccessibleAction(o, QAccessibleActionInterface::pressAction())) {
        later(o, [](QObject *t) { doAccessibleAction(t, QAccessibleActionInterface::pressAction()); });
        return ok(j, "semantic");
    }
    // QAbstractButton::click(), then a QML `signal clicked()`.
    for (const char *name : {"click", "clicked"}) {
        if (hasMethod(o, (std::string(name) + "()").c_str())) {
            const QByteArray method(name);
            later(o, [method](QObject *t) { QMetaObject::invokeMethod(t, method.constData()); });
            return ok(j, "semantic");
        }
    }
    if (noFallback)
        return error(j, "unsupported",
                     QStringLiteral("no press action, click() or clicked(); "
                                    "without --no-fallback a synthetic click is sent"));
    if (syntheticClick(o))
        return ok(j, "in_process");
    error(j, "unsupported", QStringLiteral("the element has no press action and no position"));
}

void focus(QObject *o)
{
    if (o->isWidgetType()) {
        QWidget *w = static_cast<QWidget *>(o);
        w->activateWindow();
        w->setFocus(Qt::OtherFocusReason);
    } else if (QQuickItem *it = qobject_cast<QQuickItem *>(o)) {
        if (it->window())
            it->window()->requestActivate();
        it->forceActiveFocus(Qt::OtherFocusReason);
    } else if (QWindow *w = qobject_cast<QWindow *>(o)) {
        w->requestActivate();
    }
}

void focusAction(QObject *o, Json &j)
{
    if (o->isWidgetType() && static_cast<QWidget *>(o)->focusPolicy() == Qt::NoFocus)
        return error(j, "unsupported", QStringLiteral("the widget does not take the focus"));
    if (hasAccessibleAction(o, QAccessibleActionInterface::setFocusAction())) {
        later(o, [](QObject *t) {
            doAccessibleAction(t, QAccessibleActionInterface::setFocusAction());
        });
        return ok(j, "semantic");
    }
    later(o, [](QObject *t) { focus(t); });
    ok(j, "semantic");
}

void setValue(QObject *o, const QString &value, Json &j)
{
    if (writable(o, "text")) {
        later(o, [value](QObject *t) { t->setProperty("text", value); });
        return ok(j, "semantic");
    }
    if (writable(o, "value")) {
        const QMetaObject *mo = o->metaObject();
        QVariant v(value);
        if (!v.convert(mo->property(mo->indexOfProperty("value")).userType()))
            return error(j, "usage", QStringLiteral("`") + value
                                         + QStringLiteral("` is not a value this element takes"));
        later(o, [v](QObject *t) { t->setProperty("value", v); });
        return ok(j, "semantic");
    }
    QAccessibleInterface *a = accessible(o);
    if (a && a->valueInterface()) {
        later(o, [value](QObject *t) {
            if (QAccessibleInterface *a = accessible(t))
                if (QAccessibleValueInterface *vi = a->valueInterface())
                    vi->setCurrentValue(QVariant(value));
        });
        return ok(j, "semantic");
    }
    error(j, "unsupported", QStringLiteral("the element has no writable text or value"));
}

void toggle(QObject *o, bool noFallback, Json &j)
{
    if (hasAccessibleAction(o, QAccessibleActionInterface::toggleAction())) {
        later(o, [](QObject *t) { doAccessibleAction(t, QAccessibleActionInterface::toggleAction()); });
        return ok(j, "semantic");
    }
    if (hasMethod(o, "toggle()")) {
        later(o, [](QObject *t) { QMetaObject::invokeMethod(t, "toggle"); });
        return ok(j, "semantic");
    }
    if (writable(o, "checked")) {
        later(o, [](QObject *t) { t->setProperty("checked", !t->property("checked").toBool()); });
        return ok(j, "semantic");
    }
    if (!noFallback && syntheticClick(o))
        return ok(j, "in_process");
    error(j, "unsupported", QStringLiteral("the element has no toggle action or `checked`"));
}

void act(const Request &req, Json &j)
{
    QObject *o = lookup(req.value("id"), j);
    if (!o || !usable(o, j))
        return;
    const QString action = req.value("action");
    const bool noFallback = req.value("no_fallback") == QLatin1String("true");
    if (action == QLatin1String("invoke"))
        invoke(o, noFallback, j);
    else if (action == QLatin1String("focus"))
        focusAction(o, j);
    else if (action == QLatin1String("set_value"))
        setValue(o, req.value("value"), j);
    else if (action == QLatin1String("toggle"))
        toggle(o, noFallback, j);
    else
        error(j, "unsupported", QStringLiteral("the probe has no action `") + action
                                    + QStringLiteral("`"));
}

// ------------------------------------------------------------------- keys

struct Key
{
    int key = 0;
    QString text;
};

struct Named
{
    const char *name;
    int key;
    const char *text;
};

const Named kNamedKeys[] = {
    {"enter", Qt::Key_Return, "\r"},     {"return", Qt::Key_Return, "\r"},
    {"tab", Qt::Key_Tab, "\t"},          {"escape", Qt::Key_Escape, ""},
    {"esc", Qt::Key_Escape, ""},         {"backspace", Qt::Key_Backspace, "\b"},
    {"delete", Qt::Key_Delete, ""},      {"del", Qt::Key_Delete, ""},
    {"insert", Qt::Key_Insert, ""},      {"space", Qt::Key_Space, " "},
    {"home", Qt::Key_Home, ""},          {"end", Qt::Key_End, ""},
    {"pageup", Qt::Key_PageUp, ""},      {"pagedown", Qt::Key_PageDown, ""},
    {"up", Qt::Key_Up, ""},              {"down", Qt::Key_Down, ""},
    {"left", Qt::Key_Left, ""},          {"right", Qt::Key_Right, ""},
    {"menu", Qt::Key_Menu, ""},          {"minus", Qt::Key_Minus, "-"},
    {"equal", Qt::Key_Equal, "="},       {"comma", Qt::Key_Comma, ","},
    {"period", Qt::Key_Period, "."},     {"slash", Qt::Key_Slash, "/"},
    {"semicolon", Qt::Key_Semicolon, ";"}, {"apostrophe", Qt::Key_Apostrophe, "'"},
    {"grave", Qt::Key_QuoteLeft, "`"},   {"backslash", Qt::Key_Backslash, "\\"},
    {"bracketleft", Qt::Key_BracketLeft, "["}, {"bracketright", Qt::Key_BracketRight, "]"},
};

// One character as a key: Qt key codes of printable ASCII are the upper-case
// character; other characters travel as text with Key_unknown.
Key charKey(const QString &ch)
{
    Key k;
    k.text = ch;
    if (ch == QLatin1String("\n") || ch == QLatin1String("\r")) {
        k.key = Qt::Key_Return;
        k.text = QStringLiteral("\r");
    } else if (ch == QLatin1String("\t")) {
        k.key = Qt::Key_Tab;
    } else if (ch.size() == 1 && ch[0].unicode() >= 0x20 && ch[0].unicode() < 0x7f) {
        k.key = ch[0].toUpper().unicode();
    } else {
        k.key = Qt::Key_unknown;
    }
    return k;
}

bool parseChord(const QString &chord, Key &key, Qt::KeyboardModifiers &mods, QString &bad)
{
    QStringList parts = chord.trimmed().split(QLatin1Char('+'));
    // `ctrl++` and `+`: the last part is the `+` key itself.
    if (chord.endsWith(QLatin1String("++")) || chord.trimmed() == QLatin1String("+")) {
        while (!parts.isEmpty() && parts.last().isEmpty())
            parts.removeLast();
        parts.append(QStringLiteral("+"));
    }
    if (parts.isEmpty() || parts.last().isEmpty()) {
        bad = chord;
        return false;
    }
    const QString last = parts.takeLast().trimmed();
    for (const QString &raw : parts) {
        const QString m = raw.trimmed().toLower();
        if (m == QLatin1String("ctrl") || m == QLatin1String("control"))
            mods |= Qt::ControlModifier;
        else if (m == QLatin1String("shift"))
            mods |= Qt::ShiftModifier;
        else if (m == QLatin1String("alt") || m == QLatin1String("altgr"))
            mods |= Qt::AltModifier;
        else if (m == QLatin1String("meta") || m == QLatin1String("super")
                 || m == QLatin1String("win") || m == QLatin1String("cmd"))
            mods |= Qt::MetaModifier;
        else {
            bad = raw;
            return false;
        }
    }
    const QString lower = last.toLower();
    bool found = false;
    for (const Named &n : kNamedKeys) {
        if (lower == QLatin1String(n.name)) {
            key.key = n.key;
            key.text = QString::fromLatin1(n.text);
            found = true;
            break;
        }
    }
    if (!found && lower.size() > 1 && lower[0] == QLatin1Char('f')) {
        bool ok = false;
        const int n = lower.mid(1).toInt(&ok);
        if (ok && n >= 1 && n <= 35) {
            key.key = Qt::Key_F1 + n - 1;
            found = true;
        }
    }
    if (!found && last.size() == 1) {
        key = charKey((mods & Qt::ShiftModifier) ? last.toUpper() : last.toLower());
        found = true;
    }
    if (!found) {
        bad = last;
        return false;
    }
    // A chord with ctrl, alt or meta types nothing (QKeySequence matches the key).
    if (mods & (Qt::ControlModifier | Qt::AltModifier | Qt::MetaModifier))
        key.text.clear();
    return true;
}

void sendKey(QObject *receiver, const Key &k, Qt::KeyboardModifiers mods)
{
    QCoreApplication::postEvent(receiver, new QKeyEvent(QEvent::KeyPress, k.key, mods, k.text));
    QCoreApplication::postEvent(receiver, new QKeyEvent(QEvent::KeyRelease, k.key, mods, k.text));
}

// The element named by `id` (focused first), else the focused object.
QObject *keyTarget(const Request &req, Json &j)
{
    if (req.has("id")) {
        QObject *o = lookup(req.value("id"), j);
        if (!o || !usable(o, j))
            return nullptr;
        focus(o);
        return o;
    }
    QObject *o = QGuiApplication::focusObject();
    if (!o)
        error(j, "not_found", QStringLiteral("no element of the application has the focus"));
    return o;
}

void key(const Request &req, Json &j)
{
    Key k;
    Qt::KeyboardModifiers mods = Qt::NoModifier;
    QString bad;
    if (!parseChord(req.value("chord"), k, mods, bad))
        return error(j, "usage", QStringLiteral("unknown key `") + bad + QStringLiteral("`"));
    QObject *o = keyTarget(req, j);
    if (!o)
        return;
    later(o, [k, mods](QObject *t) { sendKey(t, k, mods); });
    ok(j, "in_process");
}

void type(const Request &req, Json &j)
{
    QObject *o = keyTarget(req, j);
    if (!o)
        return;
    const QString text = req.value("text");
    later(o, [text](QObject *t) {
        for (int i = 0; i < text.size(); ++i) {
            int n = 1;
            if (text[i].isHighSurrogate() && i + 1 < text.size())
                n = 2;
            sendKey(t, charKey(text.mid(i, n)), Qt::NoModifier);
            i += n - 1;
        }
    });
    ok(j, "in_process");
}

// ----------------------------------------------------------------- server

QByteArray handle(const QByteArray &line)
{
    Json j;
    Request req;
    if (!req.parse(QString::fromUtf8(line).trimmed())) {
        error(j, "usage", QStringLiteral("a request is one JSON object per line"));
        return j.utf8();
    }
    const QString cmd = req.value("cmd");
    if (cmd == QLatin1String("hello")) {
        j.beginObject();
        writeHeader(j);
        j.endObject();
    } else if (cmd == QLatin1String("tree")) {
        tree(req, j);
    } else if (cmd == QLatin1String("act")) {
        act(req, j);
    } else if (cmd == QLatin1String("key")) {
        key(req, j);
    } else if (cmd == QLatin1String("type")) {
        type(req, j);
    } else {
        error(j, "usage", QStringLiteral("unknown cmd `") + cmd + QStringLiteral("`"));
    }
    return j.utf8();
}

void startServer()
{
    // Quick items publish accessible names and roles only once accessibility
    // is active; without the AT-SPI bridge nobody else turns it on.
    QAccessible::setActive(true);

#ifdef Q_OS_WIN
    // QLocalServer on Windows: a bare name is the pipe \\.\pipe\<name>.
    const QString path = QStringLiteral("guiro-qt5-")
                         + QString::number(QCoreApplication::applicationPid());
#else
    QString dir = QString::fromLocal8Bit(qgetenv("XDG_RUNTIME_DIR"));
    if (dir.isEmpty())
        dir = QDir::tempPath() + QStringLiteral("/guiro-") + QString::number(getuid());
    else
        dir += QStringLiteral("/guiro");
    const QByteArray native = QFile::encodeName(dir);
    mkdir(native.constData(), 0700);
    // The temp directory is shared: another user may have put a directory or
    // a link of that name there first (batch 30).
    struct stat st;
    if (lstat(native.constData(), &st) != 0 || !S_ISDIR(st.st_mode) || st.st_uid != geteuid()
        || chmod(native.constData(), 0700) != 0) {
        std::fprintf(stderr, "guiro-probe: %s is not a directory of this user, not listening\n",
                     native.constData());
        return;
    }
    const QString path = dir + QStringLiteral("/qt5-")
                         + QString::number(QCoreApplication::applicationPid())
                         + QStringLiteral(".sock");
#endif
    QLocalServer::removeServer(path);

    QLocalServer *server = new QLocalServer(QCoreApplication::instance());
    server->setSocketOptions(QLocalServer::UserAccessOption);
    if (!server->listen(path)) {
        std::fprintf(stderr, "guiro-probe: listen %s failed: %s\n", qPrintable(path),
                     qPrintable(server->errorString()));
        return;
    }
    QObject::connect(server, &QLocalServer::newConnection, server, [server]() {
        while (QLocalSocket *s = server->nextPendingConnection()) {
            QObject::connect(s, &QLocalSocket::disconnected, s, &QObject::deleteLater);
            QObject::connect(s, &QLocalSocket::readyRead, s, [s]() {
                while (s->canReadLine()) {
                    s->write(handle(s->readLine()));
                    s->write("\n");
                }
            });
        }
    });
    std::fprintf(stderr, "guiro-probe: listening on %s (Qt %s)\n", qPrintable(path), qVersion());
}

// The variable that loaded the probe (macOS: dyld, batch 14).
#ifdef Q_OS_MACOS
const char *const kPreloadVar = "DYLD_INSERT_LIBRARIES";
#elif !defined(Q_OS_WIN)
const char *const kPreloadVar = "LD_PRELOAD";
#endif

// Processes the application starts should not load the probe: it serves one
// application, the one guiro launched.
void forgetPreload()
{
#ifdef Q_OS_WIN
    // A DLL loaded with LoadLibraryW is not inherited by child processes.
#else
    const char *preload = std::getenv(kPreloadVar);
    if (!preload)
        return;
    std::string kept;
    std::string all(preload);
    size_t start = 0;
    while (start <= all.size()) {
        size_t end = all.find_first_of(": ", start);
        if (end == std::string::npos)
            end = all.size();
        const std::string entry = all.substr(start, end - start);
        if (!entry.empty() && entry.find("libguiro_qt5_probe") == std::string::npos) {
            if (!kept.empty())
                kept += ':';
            kept += entry;
        }
        start = end + 1;
    }
    if (kept.empty())
        unsetenv(kPreloadVar);
    else
        setenv(kPreloadVar, kept.c_str(), 1);
#endif
}

void onStartup()
{
    if (g_previousStartup)
        g_previousStartup();
    forgetPreload();
    // The hook runs inside QCoreApplication's constructor; finish the setup
    // from the event loop, once QGuiApplication is fully initialised.
    QTimer::singleShot(0, QCoreApplication::instance(), &startServer);
}

#ifndef Q_OS_WIN
__attribute__((constructor))
#endif
void install()
{
    if (qtHookData[kHookDataSize] <= quintptr(kStartupHook))
        return;
    g_previousStartup = reinterpret_cast<StartupCallback>(qtHookData[kStartupHook]);
    qtHookData[kStartupHook] = reinterpret_cast<quintptr>(&onStartup);
}

#ifdef Q_OS_WIN
// MSVC has no constructor attribute: a static object's constructor runs when
// LoadLibraryW loads the DLL.
struct Installer
{
    Installer() { install(); }
} g_installer;
#endif

} // namespace
