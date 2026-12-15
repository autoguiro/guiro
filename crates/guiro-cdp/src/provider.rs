//! [`CdpProvider`]: every application of the [`registry`](crate::registry) as
//! a tree — the application, its pages as windows, each page's accessibility
//! tree under them.
//!
//! Keys: `cdp:<pid>` (application), `cdp:<pid>:<target>` (page),
//! `cdp:<pid>:<target>:b<backendNodeId>` (element; `a<AX id>` for the few
//! nodes without a DOM node).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, Handle, Image,
    MouseButton, Node, Provider, Result, Role, Shot, Source, State, Via,
};
use serde_json::{Value, json};

use crate::conn::{Session, Target, targets};
use crate::keys::chord_events;
use crate::map::{Layout, Page, View, build};
use crate::registry::{self, Endpoint};

/// A page read this recently is read again only when an action needs it.
const FRESH: Duration = Duration::from_millis(300);
/// The page's own handlers run after an action (a menu opens on the next
/// frame); the node is re-read after this.
const SETTLE: Duration = Duration::from_millis(150);

struct Cached {
    at: Instant,
    page: Arc<Page>,
    view: View,
}

#[derive(Default)]
struct Inner {
    endpoints: Vec<Endpoint>,
    targets: HashMap<u32, (Instant, Vec<Target>)>,
    sessions: HashMap<String, Session>,
    pages: HashMap<String, Cached>,
}

pub struct CdpProvider {
    inner: Mutex<Inner>,
}

/// A parsed key.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    pid: u32,
    target: Option<String>,
    node: Option<String>,
}

fn parse_key(key: &str) -> Option<Key> {
    let rest = key.strip_prefix("cdp:")?;
    let mut parts = rest.splitn(3, ':');
    let pid = parts.next()?.parse().ok()?;
    let target = parts.next().map(str::to_owned);
    let node = parts.next().map(str::to_owned);
    Some(Key { pid, target, node })
}

fn app_key(pid: u32) -> String {
    format!("cdp:{pid}")
}

fn window_key(pid: u32, target: &str) -> String {
    format!("cdp:{pid}:{target}")
}

fn node_key(pid: u32, target: &str, node: &str) -> String {
    format!("cdp:{pid}:{target}:{node}")
}

fn stale(key: &str) -> Error {
    Error::stale(format!("{key} is gone")).with_fix("read the tree again: the page has changed")
}

fn is_page(target: &Target) -> bool {
    matches!(target.kind.as_str(), "page" | "app")
}

/// JS of a click as Chromium's own default action does it (what a screen
/// reader triggers): pointer and mouse events at the element's centre,
/// then `click()`.
const CLICK_JS: &str = r"function() {
  const el = this.nodeType === 1 ? this : this.parentElement;
  if (!el) return 'none';
  if (el.scrollIntoViewIfNeeded) el.scrollIntoViewIfNeeded(); else el.scrollIntoView({block: 'nearest'});
  const r = el.getBoundingClientRect();
  const at = {bubbles: true, cancelable: true, composed: true, view: window, button: 0,
              clientX: r.x + r.width / 2, clientY: r.y + r.height / 2};
  const P = window.PointerEvent || MouseEvent;
  el.dispatchEvent(new P('pointerdown', {...at, buttons: 1, pointerId: 1, pointerType: 'mouse', isPrimary: true}));
  el.dispatchEvent(new MouseEvent('mousedown', {...at, buttons: 1, detail: 1}));
  el.dispatchEvent(new P('pointerup', {...at, buttons: 0, pointerId: 1, pointerType: 'mouse', isPrimary: true}));
  el.dispatchEvent(new MouseEvent('mouseup', {...at, buttons: 0, detail: 1}));
  el.click();
  return 'click';
}";

/// JS of `set_value`: the value setter React and friends listen behind,
/// then `input`/`change`; rich text through the editing commands.
const SET_VALUE_JS: &str = r"function(v) {
  const el = this.nodeType === 1 ? this : this.parentElement;
  if (!el) return 'none';
  el.focus();
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) {
    const proto = Object.getPrototypeOf(el);
    const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
    setter.call(el, v);
    el.dispatchEvent(new Event('input', {bubbles: true}));
    el.dispatchEvent(new Event('change', {bubbles: true}));
    return 'value';
  }
  if (el.isContentEditable) {
    document.execCommand('selectAll');
    document.execCommand('insertText', false, v);
    return 'editable';
  }
  return 'none';
}";

const VIEW_JS: &str =
    "[innerWidth, innerHeight, outerWidth, outerHeight, devicePixelRatio, screenX, screenY]";

impl CdpProvider {
    /// Every application started with `guiro launch --cdp` that still runs.
    #[must_use]
    pub fn connect() -> Self {
        Self {
            inner: Mutex::new(Inner {
                endpoints: registry::endpoints(),
                ..Inner::default()
            }),
        }
    }

    /// Whether any application has a DevTools port now.
    #[must_use]
    pub fn has_apps(&self) -> bool {
        !self.lock().endpoints.is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn endpoint(inner: &mut Inner, pid: u32) -> Result<Endpoint> {
        if let Some(found) = inner.endpoints.iter().find(|e| e.pid == pid) {
            return Ok(found.clone());
        }
        inner.endpoints = registry::endpoints();
        inner
            .endpoints
            .iter()
            .find(|e| e.pid == pid)
            .cloned()
            .ok_or_else(|| stale(&app_key(pid)))
    }

    /// The page targets of an application (cached for [`FRESH`]).
    fn pages_of(inner: &mut Inner, endpoint: &Endpoint, fresh: bool) -> Result<Vec<Target>> {
        if !fresh
            && let Some((at, list)) = inner.targets.get(&endpoint.pid)
            && at.elapsed() < FRESH
        {
            return Ok(list.clone());
        }
        let list: Vec<Target> = match targets(endpoint.port) {
            Ok(list) => list.into_iter().filter(is_page).collect(),
            Err(err) => {
                inner.targets.remove(&endpoint.pid);
                if !registry::alive(endpoint.pid) {
                    registry::forget(endpoint.pid);
                    inner.endpoints.retain(|e| e.pid != endpoint.pid);
                }
                return Err(err);
            }
        };
        inner
            .targets
            .insert(endpoint.pid, (Instant::now(), list.clone()));
        Ok(list)
    }

    fn target(inner: &mut Inner, endpoint: &Endpoint, id: &str) -> Result<Target> {
        if let Some(found) = Self::pages_of(inner, endpoint, false)?
            .into_iter()
            .find(|t| t.id == id)
        {
            return Ok(found);
        }
        Self::pages_of(inner, endpoint, true)?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| stale(&window_key(endpoint.pid, id)))
    }

    /// `method` on the page's socket; a socket that closed is opened again once.
    fn call(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        for attempt in 0..2 {
            if !inner.sessions.contains_key(&target.id) {
                let mut session = Session::open(endpoint.port, &target.ws)?;
                // Keeps the renderer's accessibility tree alive between
                // calls, so its node ids stay the same.
                let _ = session.call("Accessibility.enable", json!({}));
                inner.sessions.insert(target.id.clone(), session);
            }
            let session = inner
                .sessions
                .get_mut(&target.id)
                .ok_or_else(|| Error::internal("CDP session vanished"))?;
            match session.call(method, params.clone()) {
                Err(err) if err.code == ErrorCode::Stale && attempt == 0 => {
                    inner.sessions.remove(&target.id);
                }
                answer => return answer,
            }
        }
        Err(Error::stale(format!("{method}: the page does not answer")))
    }

    /// The page's map, read again when older than [`FRESH`] or when `fresh`.
    fn page(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        fresh: bool,
    ) -> Result<(Arc<Page>, View)> {
        if !fresh
            && let Some(cached) = inner.pages.get(&target.id)
            && cached.at.elapsed() < FRESH
        {
            return Ok((cached.page.clone(), cached.view));
        }
        let tree = Self::call(
            inner,
            endpoint,
            target,
            "Accessibility.getFullAXTree",
            json!({}),
        )?;
        let snapshot = Self::call(
            inner,
            endpoint,
            target,
            "DOMSnapshot.captureSnapshot",
            json!({ "computedStyles": [] }),
        )
        .unwrap_or(Value::Null);
        let view = Self::call(
            inner,
            endpoint,
            target,
            "Runtime.evaluate",
            json!({ "expression": VIEW_JS, "returnByValue": true }),
        )
        .ok()
        .and_then(|reply| {
            reply["result"]["value"].as_array().map(|v| {
                v.iter()
                    .map(|n| n.as_f64().unwrap_or(0.0))
                    .collect::<Vec<_>>()
            })
        })
        .map_or_else(View::default, |numbers| View::from_numbers(&numbers));
        let nodes = tree
            .get("nodes")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let layout = Layout::from_snapshot(&snapshot, view.dpr);
        let page = Arc::new(build(nodes, &layout, &view, &endpoint.app, endpoint.pid));
        inner.pages.insert(
            target.id.clone(),
            Cached {
                at: Instant::now(),
                page: page.clone(),
                view,
            },
        );
        Ok((page, view))
    }

    fn app_node(endpoint: &Endpoint, pages: usize) -> Node {
        let mut node = Node::new(Role::Application, Source::Cdp);
        node.native_role = Some("browser".to_owned());
        node.name = Some(endpoint.app.clone());
        node.app = Some(endpoint.app.clone());
        node.pid = Some(endpoint.pid);
        node.states
            .extend([State::Enabled, State::Visible, State::Showing]);
        node.child_count = pages;
        node
    }

    fn window_node(endpoint: &Endpoint, target: &Target, page: &Page, view: &View) -> Node {
        let mut node = Node::new(Role::Window, Source::Cdp);
        node.native_role = Some(target.kind.clone());
        node.name = (!target.title.is_empty()).then(|| target.title.clone());
        node.description = (!target.url.is_empty()).then(|| target.url.clone());
        node.class = Some("page".to_owned());
        node.app = Some(endpoint.app.clone());
        node.pid = Some(endpoint.pid);
        let (window, screen) = view.window();
        if window.w > 0 && window.h > 0 {
            node.window_bounds = Some(window);
            node.bounds = screen;
        }
        node.states
            .extend([State::Enabled, State::Visible, State::Showing]);
        node.child_count = page.top.len();
        node
    }

    fn windows(inner: &mut Inner, endpoint: &Endpoint) -> Result<Vec<(Handle, Node)>> {
        let mut out = Vec::new();
        for target in Self::pages_of(inner, endpoint, false)? {
            // A page that closed between the list and the read is skipped.
            let Ok((page, view)) = Self::page(inner, endpoint, &target, false) else {
                continue;
            };
            out.push((
                Handle::opaque(window_key(endpoint.pid, &target.id)),
                Self::window_node(endpoint, &target, &page, &view),
            ));
        }
        Ok(out)
    }

    /// The element a key names, from a page read now when `fresh`.
    fn element(
        inner: &mut Inner,
        key: &str,
        fresh: bool,
    ) -> Result<(Endpoint, Target, Arc<Page>, usize)> {
        let parsed = parse_key(key).ok_or_else(|| stale(key))?;
        let (Some(target_id), Some(node)) = (parsed.target.as_deref(), parsed.node.as_deref())
        else {
            return Err(Error::unsupported(format!("{key} is not an element")));
        };
        let endpoint = Self::endpoint(inner, parsed.pid)?;
        let target = Self::target(inner, &endpoint, target_id)?;
        let (page, _) = Self::page(inner, &endpoint, &target, fresh)?;
        let index = page
            .entries
            .iter()
            .position(|entry| entry.key == node)
            .ok_or_else(|| stale(key))?;
        Ok((endpoint, target, page, index))
    }

    /// A fresh read of the element of `key`; when its DOM node is gone, the
    /// one entry that is `known` drawn again ([`Page::twin`]).
    fn locate(
        inner: &mut Inner,
        key: &str,
        known: Option<&Node>,
    ) -> Result<(Endpoint, Target, Arc<Page>, usize)> {
        match Self::element(inner, key, true) {
            Err(err) if err.code == ErrorCode::Stale => {
                let Some(known) = known else { return Err(err) };
                let Some(Key {
                    pid,
                    target: Some(target_id),
                    ..
                }) = parse_key(key)
                else {
                    return Err(err);
                };
                let endpoint = Self::endpoint(inner, pid)?;
                let target = Self::target(inner, &endpoint, &target_id)?;
                let (page, _) = Self::page(inner, &endpoint, &target, false)?;
                let index = page.twin(known).ok_or(err)?;
                Ok((endpoint, target, page, index))
            }
            other => other,
        }
    }

    fn object_of(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        backend: i64,
    ) -> Result<String> {
        let reply = Self::call(
            inner,
            endpoint,
            target,
            "DOM.resolveNode",
            json!({ "backendNodeId": backend }),
        )?;
        reply["object"]["objectId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::stale(format!("DOM node {backend} has no object")))
    }

    fn call_on(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        backend: i64,
        function: &str,
        args: &[Value],
    ) -> Result<Value> {
        let object = Self::object_of(inner, endpoint, target, backend)?;
        let arguments: Vec<Value> = args.iter().map(|v| json!({ "value": v })).collect();
        let reply = Self::call(
            inner,
            endpoint,
            target,
            "Runtime.callFunctionOn",
            json!({
                "objectId": object,
                "functionDeclaration": function,
                "arguments": arguments,
                "returnByValue": true,
                "userGesture": true,
            }),
        )?;
        if let Some(details) = reply.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("exception");
            return Err(Error::internal(format!("in the page: {text}")));
        }
        Ok(reply["result"]["value"].clone())
    }

    /// The element's centre in viewport CSS pixels, scrolled into view.
    fn centre(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        backend: i64,
    ) -> Result<(f64, f64)> {
        let _ = Self::call(
            inner,
            endpoint,
            target,
            "DOM.scrollIntoViewIfNeeded",
            json!({ "backendNodeId": backend }),
        );
        let reply = Self::call(
            inner,
            endpoint,
            target,
            "DOM.getContentQuads",
            json!({ "backendNodeId": backend }),
        )?;
        let quad: Vec<f64> = reply["quads"][0]
            .as_array()
            .map(|q| q.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        if quad.len() != 8 {
            return Err(Error::unsupported(
                "the element has no box on screen (hidden or zero-sized)",
            ));
        }
        let x = (quad[0] + quad[2] + quad[4] + quad[6]) / 4.0;
        let y = (quad[1] + quad[3] + quad[5] + quad[7]) / 4.0;
        Ok((x, y))
    }

    fn mouse(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        (x, y): (f64, f64),
        button: MouseButton,
        count: u32,
    ) -> Result<()> {
        let name = match button {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
        };
        let base = json!({ "x": x, "y": y });
        let mut moved = base.clone();
        moved["type"] = json!("mouseMoved");
        Self::call(inner, endpoint, target, "Input.dispatchMouseEvent", moved)?;
        for n in 1..=count.max(1) {
            for kind in ["mousePressed", "mouseReleased"] {
                let mut event = base.clone();
                event["type"] = json!(kind);
                event["button"] = json!(name);
                event["clickCount"] = json!(n);
                Self::call(inner, endpoint, target, "Input.dispatchMouseEvent", event)?;
            }
        }
        Ok(())
    }

    fn keys(inner: &mut Inner, endpoint: &Endpoint, target: &Target, chord: &str) -> Result<()> {
        for event in chord_events(chord)? {
            Self::call(inner, endpoint, target, "Input.dispatchKeyEvent", event)?;
        }
        Ok(())
    }

    fn focus_dom(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        backend: i64,
    ) -> Result<()> {
        Self::call(
            inner,
            endpoint,
            target,
            "DOM.focus",
            json!({ "backendNodeId": backend }),
        )
        .map(|_| ())
        .map_err(|err| {
            if err.code == ErrorCode::Internal {
                Error::unsupported(format!("the element cannot take focus: {}", err.message))
            } else {
                err
            }
        })
    }

    /// Does the action; returns how it got there.
    #[allow(clippy::too_many_lines)]
    fn act(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        node: &Node,
        backend: i64,
        action: &Action,
    ) -> Result<Via> {
        let click = |inner: &mut Inner| -> Result<Via> {
            match Self::call_on(inner, endpoint, target, backend, CLICK_JS, &[]) {
                Ok(Value::String(done)) if done == "click" => Ok(Via::Semantic),
                Ok(_) | Err(_) if !action.no_fallback => {
                    let at = Self::centre(inner, endpoint, target, backend)?;
                    Self::mouse(inner, endpoint, target, at, MouseButton::Left, 1)?;
                    Ok(Via::InProcess)
                }
                Ok(_) => Err(Error::unsupported("the node is not an element")),
                Err(err) => Err(err),
            }
        };
        let expanded = node.states.contains(&State::Expanded);
        match action.kind {
            ActionKind::Invoke | ActionKind::Toggle => click(inner),
            ActionKind::Select => {
                if node.states.contains(&State::Selected) {
                    Ok(Via::Semantic)
                } else {
                    click(inner)
                }
            }
            ActionKind::Expand | ActionKind::Collapse => {
                let want = action.kind == ActionKind::Expand;
                if expanded == want {
                    Ok(Via::Semantic)
                } else {
                    click(inner)
                }
            }
            ActionKind::Focus => {
                Self::focus_dom(inner, endpoint, target, backend)?;
                Ok(Via::Semantic)
            }
            ActionKind::ScrollIntoView => {
                Self::call(
                    inner,
                    endpoint,
                    target,
                    "DOM.scrollIntoViewIfNeeded",
                    json!({ "backendNodeId": backend }),
                )?;
                Ok(Via::Semantic)
            }
            ActionKind::SetValue => {
                let value = action.value.clone().unwrap_or_default();
                let how = Self::call_on(
                    inner,
                    endpoint,
                    target,
                    backend,
                    SET_VALUE_JS,
                    &[json!(value)],
                )?;
                if how.as_str().is_some_and(|how| how != "none") {
                    return Ok(Via::Semantic);
                }
                if action.no_fallback {
                    return Err(Error::unsupported(
                        "the element is neither a form field nor editable text",
                    ));
                }
                // An editor of its own (Monaco, a canvas): focus, select all, type.
                Self::focus_dom(inner, endpoint, target, backend)?;
                Self::keys(inner, endpoint, target, "ctrl+a")?;
                Self::call(
                    inner,
                    endpoint,
                    target,
                    "Input.insertText",
                    json!({ "text": value }),
                )?;
                Ok(Via::InProcess)
            }
            ActionKind::Click => {
                if action.no_fallback {
                    return Err(Error::unsupported(
                        "`click` is input; --no-fallback allows semantic actions only",
                    ));
                }
                let at = Self::centre(inner, endpoint, target, backend)?;
                Self::mouse(inner, endpoint, target, at, action.button, action.count)?;
                Ok(Via::InProcess)
            }
            ActionKind::Type => {
                Self::focus_dom(inner, endpoint, target, backend)?;
                Self::call(
                    inner,
                    endpoint,
                    target,
                    "Input.insertText",
                    json!({ "text": action.text.clone().unwrap_or_default() }),
                )?;
                Ok(Via::InProcess)
            }
            ActionKind::Key => {
                Self::focus_dom(inner, endpoint, target, backend)?;
                Self::keys(
                    inner,
                    endpoint,
                    target,
                    action.chord.as_deref().unwrap_or_default(),
                )?;
                Ok(Via::InProcess)
            }
        }
    }

    /// The node after the action shows what the action promised (§4: no
    /// "ok" for a toggle that did not toggle).
    fn verify(before: &Node, after: &Node, action: &Action) -> Result<()> {
        let has = |node: &Node, state| node.states.contains(&state);
        let problem = match action.kind {
            ActionKind::Toggle
                if has(before, State::Checkable)
                    && has(before, State::Checked) == has(after, State::Checked)
                    && has(before, State::Mixed) == has(after, State::Mixed) =>
            {
                Some("`checked` did not change")
            }
            ActionKind::Expand if has(after, State::Expandable) && !has(after, State::Expanded) => {
                Some("the element is still collapsed")
            }
            ActionKind::Collapse if has(after, State::Expanded) => {
                Some("the element is still expanded")
            }
            _ => None,
        };
        match problem {
            Some(problem) => Err(
                Error::internal(format!("`{}` ran, but {problem}", action.kind))
                    .with_fix("the page handled the click differently: try `guiro click` on it"),
            ),
            None => Ok(()),
        }
    }

    fn capture(
        inner: &mut Inner,
        endpoint: &Endpoint,
        target: &Target,
        backend: Option<i64>,
    ) -> Result<Image> {
        let mut params = json!({ "format": "png", "fromSurface": true });
        if let Some(backend) = backend {
            let rect = Self::call_on(
                inner,
                endpoint,
                target,
                backend,
                "function() { const el = this.nodeType === 1 ? this : this.parentElement; \
                 const r = el.getBoundingClientRect(); \
                 return [r.x + scrollX, r.y + scrollY, r.width, r.height]; }",
                &[],
            )?;
            let r: Vec<f64> = rect
                .as_array()
                .map(|v| v.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default();
            if r.len() != 4 || r[2] < 1.0 || r[3] < 1.0 {
                return Err(Error::unsupported("the element has no box to capture"));
            }
            params["clip"] =
                json!({ "x": r[0], "y": r[1], "width": r[2], "height": r[3], "scale": 1 });
        }
        let reply = Self::call(inner, endpoint, target, "Page.captureScreenshot", params)?;
        let data = reply["data"]
            .as_str()
            .ok_or_else(|| Error::internal("Page.captureScreenshot gave no data"))?;
        decode_png(data)
    }
}

fn decode_png(base64_data: &str) -> Result<Image> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_data)
        .map_err(|err| Error::internal(format!("screenshot: {err}")))?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|err| Error::internal(format!("screenshot PNG: {err}")))?;
    let mut buffer = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|err| Error::internal(format!("screenshot PNG: {err}")))?;
    buffer.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buffer
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buffer.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => {
            return Err(Error::internal("screenshot PNG: palette was not expanded"));
        }
    };
    Image::new(info.width, info.height, rgba)
}

impl Provider for CdpProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        let mut inner = self.lock();
        inner.endpoints = registry::endpoints();
        let endpoints = inner.endpoints.clone();
        let mut out = Vec::new();
        for endpoint in endpoints {
            // An application whose port went away is not listed.
            let Ok(pages) = Self::pages_of(&mut inner, &endpoint, false) else {
                continue;
            };
            out.push((
                Handle::opaque(app_key(endpoint.pid)),
                Self::app_node(&endpoint, pages.len()),
            ));
        }
        Ok(out)
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of.key().is_empty() {
            return self.apps();
        }
        let parsed = parse_key(of.key()).ok_or_else(|| stale(of.key()))?;
        let mut inner = self.lock();
        let endpoint = Self::endpoint(&mut inner, parsed.pid)?;
        let Some(target_id) = parsed.target.as_deref() else {
            return Self::windows(&mut inner, &endpoint);
        };
        let target = Self::target(&mut inner, &endpoint, target_id)?;
        let (page, _) = Self::page(&mut inner, &endpoint, &target, false)?;
        let indexes = match parsed.node.as_deref() {
            None => page.top.clone(),
            Some(node) => page
                .get(node)
                .ok_or_else(|| stale(of.key()))?
                .children
                .clone(),
        };
        Ok(indexes
            .into_iter()
            .map(|i| {
                let entry = &page.entries[i];
                (
                    Handle::opaque(node_key(endpoint.pid, &target.id, &entry.key)),
                    entry.node.clone(),
                )
            })
            .collect())
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let key = handle.key();
        let parsed = parse_key(key).ok_or_else(|| stale(key))?;
        let mut inner = self.lock();
        let endpoint = Self::endpoint(&mut inner, parsed.pid)?;
        match (&parsed.target, &parsed.node) {
            (None, _) => {
                let pages = Self::pages_of(&mut inner, &endpoint, true)?;
                Ok(Self::app_node(&endpoint, pages.len()))
            }
            (Some(target_id), None) => {
                let target = Self::target(&mut inner, &endpoint, target_id)?;
                let (page, view) = Self::page(&mut inner, &endpoint, &target, false)?;
                Ok(Self::window_node(&endpoint, &target, &page, &view))
            }
            (Some(_), Some(_)) => {
                let (_, _, page, index) = Self::element(&mut inner, key, false)?;
                Ok(page.entries[index].node.clone())
            }
        }
    }

    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        // Screen coordinates of a page are known only on X11, and the a11y
        // and vision rungs answer there; CDP has no hit-test of its own here.
        Ok(None)
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        let mut inner = self.lock();
        inner.endpoints = registry::endpoints();
        for endpoint in inner.endpoints.clone() {
            let Ok(pages) = Self::pages_of(&mut inner, &endpoint, true) else {
                continue;
            };
            for target in pages {
                let has_focus = Self::call(
                    &mut inner,
                    &endpoint,
                    &target,
                    "Runtime.evaluate",
                    json!({ "expression": "document.hasFocus()", "returnByValue": true }),
                )
                .is_ok_and(|reply| reply["result"]["value"] == json!(true));
                if !has_focus {
                    continue;
                }
                let Ok((page, _)) = Self::page(&mut inner, &endpoint, &target, true) else {
                    continue;
                };
                let mut object = Self::call(
                    &mut inner,
                    &endpoint,
                    &target,
                    "Runtime.evaluate",
                    json!({ "expression": "document.activeElement" }),
                )
                .ok()
                .and_then(|reply| reply["result"]["objectId"].as_str().map(str::to_owned));
                // The active element, or its closest ancestor in the map.
                for _ in 0..64 {
                    let Some(id) = object.take() else { break };
                    let described = Self::call(
                        &mut inner,
                        &endpoint,
                        &target,
                        "DOM.describeNode",
                        json!({ "objectId": id }),
                    );
                    if let Some(entry) = described
                        .ok()
                        .and_then(|reply| reply["node"]["backendNodeId"].as_i64())
                        .and_then(|backend| page.of_backend(backend))
                    {
                        return Ok(Some((
                            Handle::opaque(node_key(endpoint.pid, &target.id, &entry.key)),
                            entry.node.clone(),
                        )));
                    }
                    object = Self::call(
                        &mut inner,
                        &endpoint,
                        &target,
                        "Runtime.callFunctionOn",
                        json!({
                            "objectId": id,
                            "functionDeclaration": "function() { return this.parentElement; }",
                        }),
                    )
                    .ok()
                    .and_then(|reply| reply["result"]["objectId"].as_str().map(str::to_owned));
                }
            }
        }
        Ok(None)
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        let key = handle.key();
        let parsed = parse_key(key).ok_or_else(|| stale(key))?;
        match (&parsed.target, &parsed.node) {
            (None, _) => Ok(None),
            (Some(_), None) => Ok(Some(Handle::opaque(app_key(parsed.pid)))),
            (Some(target), Some(_)) => {
                let mut inner = self.lock();
                let (_, _, page, index) = Self::element(&mut inner, key, false)?;
                Ok(Some(match page.entries[index].parent {
                    Some(parent) => {
                        Handle::opaque(node_key(parsed.pid, target, &page.entries[parent].key))
                    }
                    None => Handle::opaque(window_key(parsed.pid, target)),
                }))
            }
        }
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        let key = handle.key();
        let mut inner = self.lock();
        // The element as the caller found it: the last read of its page,
        // however old (resolving a selector in VS Code takes longer than
        // FRESH, and a re-read may no longer have the node).
        let known = parse_key(key).and_then(|parsed| {
            let cached = inner.pages.get(parsed.target.as_deref()?)?;
            Some(cached.page.get(parsed.node.as_deref()?)?.node.clone())
        });
        let (endpoint, target, page, index) = Self::locate(&mut inner, key, known.as_ref())?;
        let key = &node_key(endpoint.pid, &target.id, &page.entries[index].key);
        let before = page.entries[index].node.clone();
        let backend = page.entries[index]
            .backend
            .ok_or_else(|| Error::unsupported(format!("{key} has no DOM node to act on")))?;
        if !before.states.contains(&State::Enabled) && !action.kind.is_input() {
            return Err(Error::disabled(&before, &action.kind.to_string()));
        }
        let via = Self::act(&mut inner, &endpoint, &target, &before, backend, action)?;
        inner.pages.remove(&target.id);
        drop(inner);
        std::thread::sleep(SETTLE);
        let mut inner = self.lock();
        // An action may remove its element (a menu item closes its menu).
        let after = match Self::locate(&mut inner, key, Some(&before)) {
            Ok((_, _, page, index)) => page.entries[index].node.clone(),
            Err(err) if err.code == ErrorCode::Stale => before.clone(),
            Err(err) => return Err(err),
        };
        Self::verify(&before, &after, action)?;
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via,
            target: after,
        })
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        let key = handle.key();
        let mut inner = self.lock();
        let (_, _, page, index) = Self::element(&mut inner, key, false)?;
        let entry = &page.entries[index];
        let what = format!(
            "<{}> backendNodeId {}",
            entry.node.class.as_deref().unwrap_or("?"),
            entry
                .backend
                .map_or_else(|| "-".to_owned(), |b| b.to_string())
        );
        Ok(match action.kind {
            ActionKind::Invoke
            | ActionKind::Toggle
            | ActionKind::Select
            | ActionKind::Expand
            | ActionKind::Collapse => format!(
                "CDP Runtime.callFunctionOn on {what}: pointer/mouse events + click() \
                 (fallback: Input.dispatchMouseEvent at its centre)"
            ),
            ActionKind::Focus => format!("CDP DOM.focus {what}"),
            ActionKind::ScrollIntoView => format!("CDP DOM.scrollIntoViewIfNeeded {what}"),
            ActionKind::SetValue => format!(
                "CDP Runtime.callFunctionOn on {what}: value setter + input/change \
                 (fallback: DOM.focus, ctrl+a, Input.insertText)"
            ),
            ActionKind::Click => format!("CDP Input.dispatchMouseEvent at the centre of {what}"),
            ActionKind::Type => format!("CDP DOM.focus {what} + Input.insertText"),
            ActionKind::Key => format!("CDP DOM.focus {what} + Input.dispatchKeyEvent"),
        })
    }

    fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
        Err(Error::unsupported(
            "CDP events are not read: `wait` and `watch` poll the page",
        ))
    }

    fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
        Err(Error::unsupported("CDP events are not read"))
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        Err(Error::unsupported("CDP does not report the pointer"))
    }

    fn doctor(&self) -> Vec<Check> {
        crate::doctor(None)
    }

    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        let mut inner = self.lock();
        match shot {
            Shot::Screen => Err(Error::unsupported("CDP captures pages, not the screen")),
            Shot::App(name) => {
                inner.endpoints = registry::endpoints();
                let wanted = name.to_lowercase();
                let endpoint = inner
                    .endpoints
                    .iter()
                    .find(|e| e.app.to_lowercase() == wanted || e.pid.to_string() == wanted)
                    .cloned()
                    .ok_or_else(|| Error::unsupported(format!("{name} has no DevTools port")))?;
                let target = Self::pages_of(&mut inner, &endpoint, true)?
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::not_found(format!("{name} has no open page")))?;
                Self::capture(&mut inner, &endpoint, &target, None)
            }
            Shot::Element(handle) => {
                let key = handle.key();
                let parsed = parse_key(key).ok_or_else(|| stale(key))?;
                let endpoint = Self::endpoint(&mut inner, parsed.pid)?;
                let target_id = parsed.target.as_deref().ok_or_else(|| {
                    Error::unsupported("capture a window or an element of the application")
                })?;
                let target = Self::target(&mut inner, &endpoint, target_id)?;
                let backend = match parsed.node {
                    None => None,
                    Some(_) => {
                        let (_, _, page, index) = Self::element(&mut inner, key, false)?;
                        Some(page.entries[index].backend.ok_or_else(|| {
                            Error::unsupported(format!("{key} has no DOM node to capture"))
                        })?)
                    }
                };
                Self::capture(&mut inner, &endpoint, &target, backend)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        assert_eq!(
            parse_key(&node_key(7, "AB12", "b42")),
            Some(Key {
                pid: 7,
                target: Some("AB12".to_owned()),
                node: Some("b42".to_owned())
            })
        );
        assert_eq!(parse_key(&app_key(7)).unwrap().target, None);
        assert_eq!(parse_key(&window_key(7, "AB12")).unwrap().node, None);
        assert_eq!(parse_key("1|qt5:3"), None);
    }

    #[test]
    fn a_toggle_that_did_not_toggle_is_an_error() {
        let mut before = Node::new(Role::CheckBox, Source::Cdp);
        before.states.extend([State::Enabled, State::Checkable]);
        let mut after = before.clone();
        let toggle = Action::new(ActionKind::Toggle);
        assert!(CdpProvider::verify(&before, &after, &toggle).is_err());
        after.states.insert(State::Checked);
        assert!(CdpProvider::verify(&before, &after, &toggle).is_ok());
        let mut menu = Node::new(Role::MenuItem, Source::Cdp);
        menu.states.insert(State::Expandable);
        assert!(CdpProvider::verify(&menu, &menu, &Action::new(ActionKind::Expand)).is_err());
        menu.states.insert(State::Expanded);
        assert!(CdpProvider::verify(&menu, &menu, &Action::new(ActionKind::Expand)).is_ok());
    }

    #[test]
    fn a_page_screenshot_decodes() {
        use base64::Engine;
        let image = Image::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let png = image.to_png().unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        assert_eq!(decode_png(&data).unwrap(), image);
    }
}
