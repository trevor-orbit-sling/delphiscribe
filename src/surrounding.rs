use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    sync::LazyLock,
    time::Duration,
};

use tokio::{sync::Mutex, time::timeout};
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

/// One accessibility bus connection shared by every lookup. Opening it costs a
/// session bus connection, a `GetAddress` call and a second connection, which is
/// most of a lookup's time when done on every key release.
static BUS: LazyLock<Reusable<Connection>> = LazyLock::new(Reusable::default);

/// Holds a value that is expensive to create, such as a bus connection, and
/// replaces it only after a caller reports it broken.
struct Reusable<T> {
    slot: Mutex<Slot<T>>,
}

struct Slot<T> {
    created: u64,
    current: Option<(u64, T)>,
}

impl<T> Default for Reusable<T> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot {
                created: 0,
                current: None,
            }),
        }
    }
}

impl<T: Clone> Reusable<T> {
    /// Return the cached value and its generation, creating it when absent.
    async fn get<E, F>(&self, create: impl FnOnce() -> F) -> Result<(u64, T), E>
    where
        F: Future<Output = Result<T, E>>,
    {
        let mut slot = self.slot.lock().await;
        if let Some((generation, value)) = slot.current.as_ref() {
            return Ok((*generation, value.clone()));
        }
        let value = create().await?;
        slot.created += 1;
        slot.current = Some((slot.created, value.clone()));
        Ok((slot.created, value))
    }

    /// Drop the cached value if it is still the one the caller saw fail, so a
    /// newer replacement created by another caller survives.
    async fn discard(&self, generation: u64) {
        let mut slot = self.slot.lock().await;
        if slot
            .current
            .as_ref()
            .is_some_and(|(current, _)| *current == generation)
        {
            slot.current = None;
        }
    }
}

async fn accessibility_bus() -> zbus::Result<Connection> {
    let session = Connection::session().await?;
    let service = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus").await?;
    let address: String = service.call("GetAddress", &()).await?;
    Builder::address(address.as_str())?.build().await
}

/// Run a lookup on the shared accessibility bus. The registry's application list
/// doubles as a liveness check: if it fails the connection is replaced once.
async fn with_shared_bus<T, F>(lookup: impl Fn(Connection, Vec<Node>) -> F) -> Option<T>
where
    F: Future<Output = Option<T>>,
{
    retry_once(&BUS, accessibility_bus, registry_apps, lookup).await
}

async fn retry_once<C, T, A, CF, PF, LF>(
    cache: &Reusable<C>,
    connect: impl Fn() -> CF,
    probe: impl Fn(C) -> PF,
    lookup: impl Fn(C, A) -> LF,
) -> Option<T>
where
    C: Clone,
    CF: Future<Output = zbus::Result<C>>,
    PF: Future<Output = zbus::Result<A>>,
    LF: Future<Output = Option<T>>,
{
    for _ in 0..2 {
        let (generation, bus) = cache.get(&connect).await.ok()?;
        match probe(bus.clone()).await {
            Ok(apps) => return lookup(bus, apps).await,
            Err(_) => cache.discard(generation).await,
        }
    }
    None
}

async fn registry_apps(bus: Connection) -> zbus::Result<Vec<Node>> {
    Proxy::new(&bus, "org.a11y.atspi.Registry", ROOT, ACCESSIBLE)
        .await?
        .call("GetChildren", &())
        .await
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
    with_shared_bus(|bus, apps| async move {
        let node = focused_node(&bus, pid, apps).await?;
        if expected.is_some_and(|expected| expected != &node) {
            return None;
        }
        read_text(&bus, &node, max_chars, whole_field).await
    })
    .await
}

pub async fn focused_field(pid: u32) -> Option<Node> {
    if pid == 0 {
        return None;
    }
    timeout(
        QUERY_BUDGET,
        with_shared_bus(|bus, apps| async move {
            let node = focused_node(&bus, pid, apps).await?;
            let accessible = node_proxy(&bus, &node, ACCESSIBLE).await.ok()?;
            let role: u32 = accessible.call("GetRole", &()).await.ok()?;
            let states: Vec<u32> = accessible.call("GetState", &()).await.ok()?;
            (role != PASSWORD_TEXT && is_focused_editable(&states)).then_some(node)
        }),
    )
    .await
    .ok()?
}

async fn focused_node(bus: &Connection, pid: u32, apps: Vec<Node>) -> Option<Node> {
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

/// What voice editing needs from the focused field: the caret, the selection
/// and its text, and the text just left of the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldSnapshot {
    pub node: Node,
    pub caret: i32,
    /// The first selection as returned by the editor, which may be backwards.
    pub selection: Option<(i32, i32)>,
    pub selected: String,
    /// Up to the requested number of characters ending at the caret.
    pub before: String,
}

/// Editing reads more text than spacing does, so it gets a longer budget.
const SNAPSHOT_BUDGET: Duration = Duration::from_millis(400);

/// Read the focused editable field of `pid` for voice editing. Returns `None`
/// for password fields, read-only fields, or when the editor does not answer
/// in time. Selections longer than `max_selection` characters are reported
/// with empty text so they are never edited partially.
pub async fn snapshot(
    pid: u32,
    before_chars: usize,
    max_selection: usize,
) -> Option<FieldSnapshot> {
    if pid == 0 {
        return None;
    }
    timeout(
        SNAPSHOT_BUDGET,
        with_shared_bus(|bus, apps| async move {
            let node = focused_node(&bus, pid, apps).await?;
            read_snapshot(&bus, node, before_chars.min(LIMIT * 2), max_selection).await
        }),
    )
    .await
    .ok()
    .flatten()
}

async fn read_snapshot(
    bus: &Connection,
    node: Node,
    before_chars: usize,
    max_selection: usize,
) -> Option<FieldSnapshot> {
    let accessible = node_proxy(bus, &node, ACCESSIBLE).await.ok()?;
    let editable = || async {
        let role: u32 = accessible.call("GetRole", &()).await.ok()?;
        let states: Vec<u32> = accessible.call("GetState", &()).await.ok()?;
        Some(role != PASSWORD_TEXT && is_focused_editable(&states))
    };
    if editable().await != Some(true) {
        return None;
    }
    let text = node_proxy(bus, &node, TEXT).await.ok()?;
    let caret: i32 = text.get_property("CaretOffset").await.ok()?;
    if caret < 0 {
        return None;
    }
    let selections: i32 = text.call("GetNSelections", &()).await.unwrap_or(0);
    let selection = if selections > 0 {
        let (start, end): (i32, i32) = text.call("GetSelection", &(0_i32,)).await.ok()?;
        (start >= 0 && end >= 0 && start != end).then_some((start, end))
    } else {
        None
    };
    let selected = match selection {
        Some((start, end)) if usize::try_from((end - start).abs()).ok()? <= max_selection => {
            let text: String = text
                .call("GetText", &(start.min(end), start.max(end)))
                .await
                .ok()?;
            text
        }
        _ => String::new(),
    };
    let wanted = i32::try_from(before_chars).ok()?;
    let start = caret.saturating_sub(wanted).max(0);
    let before: String = if start == caret {
        String::new()
    } else {
        text.call("GetText", &(start, caret)).await.ok()?
    };
    // The field may have changed role or focus while it was read.
    if editable().await != Some(true) {
        return None;
    }
    Some(FieldSnapshot {
        node,
        caret,
        selection,
        selected,
        before,
    })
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

    use std::sync::atomic::{AtomicUsize, Ordering};

    fn closed() -> zbus::Error {
        zbus::Error::InputOutput(std::io::Error::from(std::io::ErrorKind::BrokenPipe).into())
    }

    #[tokio::test]
    async fn lookups_reuse_one_connection() {
        let cache = Reusable::default();
        let connects = AtomicUsize::new(0);
        let connect = || async { Ok::<_, zbus::Error>(connects.fetch_add(1, Ordering::SeqCst)) };
        for _ in 0..5 {
            let found = retry_once(
                &cache,
                connect,
                |bus| async move { Ok(bus) },
                |bus, _| async move { Some(bus) },
            )
            .await;
            assert_eq!(found, Some(0));
        }
        assert_eq!(connects.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_broken_connection_is_replaced_once() {
        let cache = Reusable::default();
        let connects = AtomicUsize::new(0);
        let connect = || async { Ok::<_, zbus::Error>(connects.fetch_add(1, Ordering::SeqCst)) };
        // Connection 0 is broken; the lookup reconnects and succeeds on connection 1.
        let probe = |bus: usize| async move { if bus == 0 { Err(closed()) } else { Ok(()) } };
        let found = retry_once(&cache, connect, probe, |bus, ()| async move { Some(bus) }).await;
        assert_eq!(found, Some(1));
        // Later lookups keep connection 1.
        let found = retry_once(&cache, connect, probe, |bus, ()| async move { Some(bus) }).await;
        assert_eq!(found, Some(1));
        assert_eq!(connects.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_bus_that_keeps_failing_gives_up_after_one_retry() {
        let cache = Reusable::default();
        let connects = AtomicUsize::new(0);
        let connect = || async { Ok::<_, zbus::Error>(connects.fetch_add(1, Ordering::SeqCst)) };
        let found = retry_once(
            &cache,
            connect,
            |_| async { Err::<(), _>(closed()) },
            |bus, ()| async move { Some(bus) },
        )
        .await;
        assert_eq!(found, None);
        assert_eq!(connects.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn discarding_a_stale_generation_keeps_the_newer_connection() {
        let cache = Reusable::default();
        let (old, _) = cache.get(|| async { Ok::<_, ()>("old") }).await.unwrap();
        cache.discard(old).await;
        let (new, value) = cache.get(|| async { Ok::<_, ()>("new") }).await.unwrap();
        assert_ne!(old, new);
        // A second caller reporting the old connection must not drop the new one.
        cache.discard(old).await;
        let (_, kept) = cache.get(|| async { Ok::<_, ()>("third") }).await.unwrap();
        assert_eq!((value, kept), ("new", "new"));
    }
}
