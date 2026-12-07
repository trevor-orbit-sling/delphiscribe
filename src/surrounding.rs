use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::Duration,
};

use tokio::time::timeout;
use zbus::{
    Connection, Proxy,
    connection::Builder,
    fdo::DBusProxy,
    names::BusName,
    proxy::{Builder as ProxyBuilder, CacheProperties},
    zvariant::OwnedObjectPath,
};

const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const TEXT: &str = "org.a11y.atspi.Text";
const COLLECTION: &str = "org.a11y.atspi.Collection";
const ACTIVE: u32 = 1;
const DEFUNCT: u32 = 6;
const EDITABLE: u32 = 7;
const FOCUSED: u32 = 12;
const READ_ONLY: u32 = 43;
const PASSWORD_TEXT: u32 = 40;
const MATCH_ALL: i32 = 1;
const SORT_CANONICAL: u32 = 1;
const LIMIT: usize = 4096;
const QUERY_BUDGET: Duration = Duration::from_millis(120);
const WALK_LIMIT: usize = 128;

pub type Node = (String, OwnedObjectPath);

/// Read the focused editable belonging to the compositor's target PID.
pub async fn read(
    pid: u32,
    max_chars: usize,
    whole_field: bool,
    expected: Option<&Node>,
) -> Option<String> {
    if pid == 0 || max_chars == 0 {
        return None;
    }
    timeout(
        QUERY_BUDGET,
        query_context(pid, max_chars.min(LIMIT) as i32, whole_field, expected),
    )
    .await
    .ok()
    .flatten()
}

async fn accessibility_bus() -> zbus::Result<Connection> {
    let session = Connection::session().await?;
    let service = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus").await?;
    let address: String = service.call("GetAddress", &()).await?;
    Builder::address(address.as_str())?.build().await
}

async fn node_proxy<'a>(
    bus: &Connection,
    node: &'a Node,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    ProxyBuilder::<Proxy>::new(bus)
        .destination(node.0.as_str())?
        .path(node.1.as_str())?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

async fn query_context(
    pid: u32,
    max_chars: i32,
    whole_field: bool,
    expected: Option<&Node>,
) -> Option<String> {
    let bus = accessibility_bus().await.ok()?;
    let node = focused_node(&bus, pid).await?;
    if expected.is_some_and(|expected| expected != &node) {
        return None;
    }
    read_text(&bus, &node, max_chars, whole_field).await
}

pub async fn focused_field(pid: u32) -> Option<Node> {
    if pid == 0 {
        return None;
    }
    timeout(QUERY_BUDGET, async {
        let bus = accessibility_bus().await.ok()?;
        let node = focused_node(&bus, pid).await?;
        let accessible = node_proxy(&bus, &node, ACCESSIBLE).await.ok()?;
        let role: u32 = accessible.call("GetRole", &()).await.ok()?;
        let states: Vec<u32> = accessible.call("GetState", &()).await.ok()?;
        (role != PASSWORD_TEXT && is_focused_editable(&states)).then_some(node)
    })
    .await
    .ok()?
}

async fn focused_node(bus: &Connection, pid: u32) -> Option<Node> {
    let registry = Proxy::new(bus, "org.a11y.atspi.Registry", ROOT, ACCESSIBLE)
        .await
        .ok()?;
    let apps: Vec<Node> = registry.call("GetChildren", &()).await.ok()?;
    let dbus = DBusProxy::new(bus).await.ok()?;
    let mut target = None;
    for app in apps {
        let Ok(name) = BusName::try_from(app.0.as_str()) else {
            continue;
        };
        if matches!(name, BusName::Unique(_))
            && dbus.get_connection_unix_process_id(name).await.ok() == Some(pid)
        {
            // More than one accessibility application from the same PID is ambiguous.
            if target.replace(app).is_some() {
                return None;
            }
        }
    }

    let app = target?;
    match collection_focus(bus, &app).await {
        Ok(matches) if matches.len() == 1 && matches[0].0 == app.0 => matches.into_iter().next(),
        // GTK4, for example, exposes Accessible without implementing Collection.
        _ => tree_focus(bus, app).await,
    }
}

async fn collection_focus(bus: &Connection, app: &Node) -> zbus::Result<Vec<Node>> {
    let selector = (
        vec![(1_i32 << FOCUSED) | (1_i32 << EDITABLE), 0],
        MATCH_ALL,
        HashMap::<String, String>::new(),
        MATCH_ALL,
        vec![0_i32; 4],
        MATCH_ALL,
        Vec::<String>::new(),
        MATCH_ALL,
        false,
    );
    node_proxy(bus, app, COLLECTION)
        .await?
        .call("GetMatches", &(selector, SORT_CANONICAL, 2_i32, true))
        .await
}

fn has_state(states: &[u32], state: u32) -> bool {
    states
        .get((state / 32) as usize)
        .is_some_and(|word| word & (1 << (state % 32)) != 0)
}

fn is_focused_editable(states: &[u32]) -> bool {
    has_state(states, FOCUSED)
        && has_state(states, EDITABLE)
        && !has_state(states, READ_ONLY)
        && !has_state(states, DEFUNCT)
}

async fn tree_focus(bus: &Connection, app: Node) -> Option<Node> {
    let application = node_proxy(bus, &app, ACCESSIBLE).await.ok()?;
    let toplevels: Vec<Node> = application.call("GetChildren", &()).await.ok()?;
    let mut active = Vec::new();
    let mut all = Vec::new();
    for node in toplevels.into_iter().take(WALK_LIMIT) {
        if node.0 != app.0 {
            continue;
        }
        let Some(accessible) = node_proxy(bus, &node, ACCESSIBLE).await.ok() else {
            continue;
        };
        let states: Vec<u32> = accessible.call("GetState", &()).await.unwrap_or_default();
        if has_state(&states, ACTIVE) {
            active.push(node.clone());
        }
        all.push(node);
    }

    let mut queue = VecDeque::from(if active.is_empty() { all } else { active });
    let mut seen = HashSet::new();
    let mut found = None;
    while let Some(node) = queue.pop_front() {
        if node.0 != app.0 || !seen.insert(node.1.clone()) {
            continue;
        }
        if seen.len() > WALK_LIMIT {
            return None;
        }
        let Ok(accessible) = node_proxy(bus, &node, ACCESSIBLE).await else {
            continue;
        };
        let states: Vec<u32> = accessible.call("GetState", &()).await.unwrap_or_default();
        if is_focused_editable(&states) {
            if found.replace(node.clone()).is_some() {
                return None;
            }
            continue;
        }
        if !has_state(&states, DEFUNCT) {
            let children: Vec<Node> = accessible
                .call("GetChildren", &())
                .await
                .unwrap_or_default();
            queue.extend(children.into_iter().take(WALK_LIMIT));
        }
    }
    found
}

async fn read_text(
    bus: &Connection,
    node: &Node,
    max_chars: i32,
    whole_field: bool,
) -> Option<String> {
    let accessible = node_proxy(bus, node, ACCESSIBLE).await.ok()?;
    let role: u32 = accessible.call("GetRole", &()).await.ok()?;
    let states: Vec<u32> = accessible.call("GetState", &()).await.ok()?;
    if role == PASSWORD_TEXT || !is_focused_editable(&states) {
        return None;
    }

    let text = node_proxy(bus, node, TEXT).await.ok()?;
    let caret: i32 = text.get_property("CaretOffset").await.ok()?;
    if caret < 0 {
        return None;
    }

    let (start, end) = if whole_field {
        let length: i32 = text.get_property("CharacterCount").await.ok()?;
        if length < 0 {
            return None;
        }
        field_range(length, caret, max_chars)
    } else {
        // Pasting replaces a selection from its start even when the caret is at its end.
        let selections: i32 = text.call("GetNSelections", &()).await.unwrap_or(0);
        let insertion = if selections > 0 {
            let (start, end) = text
                .call::<_, _, (i32, i32)>("GetSelection", &(0_i32,))
                .await
                .ok()?;
            start.min(end).clamp(0, caret)
        } else {
            caret
        };
        (insertion.saturating_sub(max_chars).max(0), insertion)
    };

    if start == end {
        return Some(String::new());
    }
    let result: String = text.call("GetText", &(start, end)).await.ok()?;
    let role: u32 = accessible.call("GetRole", &()).await.ok()?;
    let states: Vec<u32> = accessible.call("GetState", &()).await.ok()?;
    (role != PASSWORD_TEXT
        && is_focused_editable(&states)
        && result.chars().count() <= (end - start) as usize)
        .then_some(result)
}

fn field_range(length: i32, caret: i32, max_chars: i32) -> (i32, i32) {
    let count = max_chars.min(length);
    let start = (caret.min(length) - count / 2).clamp(0, length - count);
    (start, start + count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_field_range_uses_space_available_around_the_caret() {
        assert_eq!(field_range(20, 15, 30), (0, 20));
        assert_eq!(field_range(0, 0, 30), (0, 0));
        assert_eq!(field_range(800, 300, 100), (250, 350));
        assert_eq!(field_range(800, 25, 100), (0, 100));
        assert_eq!(field_range(800, 780, 100), (700, 800));
    }
}
