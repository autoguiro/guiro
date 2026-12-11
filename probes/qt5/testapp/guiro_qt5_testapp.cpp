// Test target for the Qt 5 probe (batch 05 task 2): a QWidget window and,
// with --quick, a Qt Quick window next to it, built against the same Qt as the
// probe. The probe's acceptance runs against it where kesl-gui is not at hand.
//
//   hangui_qt5_testapp [--quick] [--cycle-focus MS]
//
// Widgets window "hangui Qt5 widgets":
//   QLineEdit #nameEdit, QPushButton "Greet" #greetButton (sets the label to
//   "Hello, <name>"), QLabel #greeting, QCheckBox "Remember" #remember,
//   QSpinBox #count, QPushButton "Reports" #reportsButton (disabled),
//   QPushButton "Quit" #quitButton.
// Quick window "hangui Qt5 quick": a custom button "View" (a QML `signal
// clicked()`, no accessible press), a status text and a TextInput.
// --cycle-focus moves the keyboard focus to the next widget every MS
// milliseconds, so `hangui watch --focus` can be checked without a person.

#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtQml/QQmlComponent>
#include <QtQml/QQmlEngine>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickWindow>
#include <QtWidgets/QApplication>
#include <QtWidgets/QCheckBox>
#include <QtWidgets/QLabel>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QSpinBox>
#include <QtWidgets/QVBoxLayout>
#include <QtWidgets/QWidget>

#include <cstdio>

namespace {

const char kQml[] = R"(
import QtQuick 2.0
Item {
    width: 320; height: 200
    Rectangle {
        id: view
        objectName: "viewButton"
        property string text: "View"
        signal clicked()
        x: 20; y: 20; width: 120; height: 32
        color: "#ddd"
        Text { anchors.centerIn: parent; text: view.text }
        MouseArea { anchors.fill: parent; onClicked: view.clicked() }
        onClicked: status.text = "Protection Center"
    }
    Text { id: status; objectName: "status"; x: 20; y: 70; text: "Start" }
    Rectangle {
        x: 20; y: 110; width: 200; height: 28; border.width: 1
        TextInput { id: input; objectName: "quickInput"; anchors.fill: parent; anchors.margins: 4 }
    }
}
)";

} // namespace

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    QApplication::setApplicationName(QStringLiteral("hangui-qt5-testapp"));

    bool quick = false;
    int cycleMs = 0;
    for (int i = 1; i < argc; ++i) {
        const QString arg = QString::fromLocal8Bit(argv[i]);
        if (arg == QLatin1String("--quick"))
            quick = true;
        else if (arg == QLatin1String("--cycle-focus") && i + 1 < argc)
            cycleMs = QString::fromLocal8Bit(argv[++i]).toInt();
    }

    QWidget window;
    window.setObjectName(QStringLiteral("mainWindow"));
    window.setWindowTitle(QStringLiteral("hangui Qt5 widgets"));
    auto *layout = new QVBoxLayout(&window);
    auto *name = new QLineEdit;
    name->setObjectName(QStringLiteral("nameEdit"));
    name->setPlaceholderText(QStringLiteral("Your name"));
    auto *greet = new QPushButton(QStringLiteral("Greet"));
    greet->setObjectName(QStringLiteral("greetButton"));
    auto *greeting = new QLabel(QStringLiteral("Nobody greeted yet"));
    greeting->setObjectName(QStringLiteral("greeting"));
    auto *remember = new QCheckBox(QStringLiteral("Remember"));
    remember->setObjectName(QStringLiteral("remember"));
    auto *count = new QSpinBox;
    count->setObjectName(QStringLiteral("count"));
    auto *reports = new QPushButton(QStringLiteral("Reports"));
    reports->setObjectName(QStringLiteral("reportsButton"));
    reports->setEnabled(false);
    auto *quit = new QPushButton(QStringLiteral("Quit"));
    quit->setObjectName(QStringLiteral("quitButton"));
    for (QWidget *w : {static_cast<QWidget *>(name), static_cast<QWidget *>(greet),
                       static_cast<QWidget *>(greeting), static_cast<QWidget *>(remember),
                       static_cast<QWidget *>(count), static_cast<QWidget *>(reports),
                       static_cast<QWidget *>(quit)})
        layout->addWidget(w);
    QObject::connect(greet, &QPushButton::clicked, greeting, [name, greeting]() {
        greeting->setText(QStringLiteral("Hello, ") + name->text());
    });
    QObject::connect(quit, &QPushButton::clicked, &app, &QApplication::quit);
    window.move(80, 80);

    // The Quick window first, so the widgets window, shown last, is the
    // active one and --cycle-focus moves a focus the probe reports.
    QQmlEngine engine;
    QQuickWindow quickWindow;
    if (quick) {
        QQmlComponent component(&engine);
        component.setData(QByteArray(kQml), QUrl());
        QQuickItem *root = qobject_cast<QQuickItem *>(component.create());
        if (!root) {
            std::fprintf(stderr, "testapp: QML failed: %s\n", qPrintable(component.errorString()));
            return 1;
        }
        root->setParentItem(quickWindow.contentItem());
        quickWindow.setTitle(QStringLiteral("hangui Qt5 quick"));
        quickWindow.resize(320, 200);
        quickWindow.setPosition(460, 80);
        quickWindow.show();
    }
    window.show();
    window.activateWindow();

    // An explicit ring, not nextInFocusChain(): the spin box's inner line
    // edit leads the chain back into the spin box and the cycle sticks there.
    QTimer cycle;
    int at = 0;
    const QList<QWidget *> ring = {name, greet, remember, count, quit};
    if (cycleMs > 0) {
        QObject::connect(&cycle, &QTimer::timeout, &window, [&at, &ring]() {
            at = (at + 1) % ring.size();
            ring.at(at)->setFocus(Qt::TabFocusReason);
        });
        cycle.start(cycleMs);
    }
    return app.exec();
}
