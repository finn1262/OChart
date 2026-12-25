# UI Automation provider bridge (issue #47)

Status: **implemented end to end** (2026-12-26). `ochart-platform` defines the OS-agnostic
accessibility tree contract, `ochart-platform-windows` projects it to Windows UI Automation
through a server-side COM provider attached to a `WindowsWindow`, and `apps/ochart` now wires
it into the real window loop: the shell semantics tree is flattened into a `UiaTree`
(`apps/ochart/src/uia_app.rs`), pushed on change, and polled `UiaActionRequest` values are
dispatched to the same handlers as pointer/keyboard input (`App::dispatch_uia_request`), with the
bridge attached in `apps/ochart/src/gfx_loop.rs` (section 5).

| Crate / file | Role |
|---|---|
| `crates/ochart-platform/src/uia.rs` | Pure contract: `UiaRole`, `UiaRect`, `UiaAction`, `UiaNode`, `UiaTree`, `UiaActionRequest`, `UiaTreeError`. No OS calls, `#![forbid(unsafe_code)]`. |
| `crates/ochart-platform-windows/src/uia.rs` | `UiaBridge`, window-message hook, hand-written COM provider objects and unit tests. |
| `crates/ochart-platform-windows/src/window.rs` | Intercepts `WM_GETOBJECT` (only `UiaRootObjectId`) and clears bridge state on `WM_NCDESTROY`; all other messages keep their previous handling. |
| `crates/ochart-platform-windows/examples/uia_demo.rs` | Demo window that attaches a bridge, shows a sample tree, applies incoming actions and prints its action log. |
| `crates/ochart-platform-windows/examples/uia_demo_verify.ps1` | External PowerShell (UIAutomationClient) check against the demo window. |

## 1. Architecture and boundaries

`ochart-ui` stays OS-free: it already produces a nested `SemanticsNode` tree (roles, names, values,
state flags, actions, physical-pixel client bounds). The composition root flattens that tree into a
flat `UiaTree` of `UiaNode`s (parent links by id, document order preserved) and hands it to
`ochart-platform-windows`. The backend turns the tree into server-side UI Automation providers and
turns UIA pattern calls into a thread-safe queue of `UiaActionRequest` values that the app polls on
the UI thread. Nothing in `ochart-platform` mentions Win32, COM or UIA control-type ids.

**No new dependencies and no Cargo.lock change.** `ochart-platform-windows/Cargo.toml` only enables
two already-locked `windows 0.101.0` features: `Win32_UI_Accessibility` and `Win32_System_Variant`
(the latter is required by the generated `IRawElementProviderSimple_Vtbl::GetPropertyValue` field
and by `SafeArrayCreateVector`). The `windows` proc-macro feature (`windows-core/proc-macros`) is
**deliberately left disabled**: `windows-implement`/`windows-interface` require `syn 2.0`, while
`serde_derive` already locks `syn 3.0.10`, and `deny.toml` sets `multiple-versions = "deny"`. The
COM objects are therefore hand-written against the `*_Vtbl` layout structs and `Interface::IID`
constants exported by the `windows` crate; the crate's `Interface` trait is used to construct typed
wrappers for `UiaReturnRawElementProvider`, `UiaHostProviderFromHwnd` and the event functions.

## 2. Contract: `ochart_platform::uia`

All types are re-exported from the crate root as well.

### 2.1 `UiaRole`

`Window, Group, Button, TextInput, Tab, TabList, List, ListItem, CheckBox, Slider, ComboBox, Dialog,
Heading, Text, RadioButton, ToolBar, StatusBar, ProgressBar, Splitter, Menu, MenuItem, Pane,
ToolTip`. `UiaRole::as_str` returns the stable role name for diagnostics and docs.

### 2.2 `UiaRect`

`{ x, y, width, height }` in **physical pixels relative to the window's client area** (the same
space as `ochart-ui` bounds). `is_valid()` requires finite values and non-negative width/height;
`is_empty()` means zero (or, for unvalidated input, negative) area; `contains(x, y)` uses the
half-open rectangle `[x, x + width) x [y, y + height)` and is always false for empty bounds.
Fully clipped items should be reported with a zero-width or zero-height rect.

### 2.3 `UiaAction` and pattern support

`UiaAction { Invoke, Toggle, Select, SetValue, Focus }`. An entry in `UiaNode::actions` advertises
a pattern; helper methods on `UiaNode` define the rules shared by tests, docs and the backend:

| Helper | Rule | UIA pattern exposed |
|---|---|---|
| `supports_invoke()` | `actions` contains `Invoke` | `IInvokeProvider` |
| `supports_toggle()` | `actions` contains `Toggle` | `IToggleProvider` |
| `supports_value()` | role is `TextInput` or `ComboBox`, **or** `actions` contains `SetValue` | `IValueProvider` |
| `value_is_read_only()` | `!(enabled && actions contains SetValue)` | `IValueProvider::IsReadOnly` |
| `supports_selection_item()` | `actions` contains `Select` | `ISelectionItemProvider` |

`Focus` is never a pattern: it is the request emitted by `IRawElementProviderFragment::SetFocus` for
any enabled, focusable node, and listing it in `actions` has no effect. `UiaNode::value_text()`
returns `value` or `""`.

### 2.4 `UiaNode`

`{ id, parent, role, name, value, description, bounds, enabled, focusable, focused, checked,
selected, actions }`.

* `UiaNode::new(id, parent, role, name, bounds)` creates an enabled, non-focusable node with no
  value/description/actions, `checked = None`, `selected = None`.
* Fluent builders: `with_value`, `with_description`, `with_bounds`, `with_enabled`,
  `with_focusable`, `with_focused`, `with_checked`, `with_selected`, `with_action`,
  `with_actions(&[...])`.
* `id` is any stable `u64` unique within the tree (for the toolkit, `Id::raw()`). `checked` and
  `selected` are tri-state: `Some(true)`, `Some(false)` or `None` (indeterminate / not applicable).

### 2.5 `UiaTree` and validation

`UiaTree { nodes: Vec<UiaNode>, focused: Option<u64> }`. The children of a node are the nodes whose
`parent` is that node, in the order they appear in `nodes` (document order).

* `UiaTree::new(nodes)` derives `focused` from the node flags; more than one flagged node fails
  with `FocusMismatch`.
* `UiaTree::with_focused(nodes, focused)` sets every node's `focused` flag to match `focused`
  (only that node ends up flagged) and fails with `MissingFocused` for an unknown id.
* `validate()` enforces: non-empty; unique ids; finite, non-negative bounds; parents exist; no
  self-parent; exactly one root (parent `None`); every node reachable from the root (no detached
  parent cycles); `focused` references an existing node and agrees with the nodes' `focused` flags.
  Errors: `Empty`, `DuplicateId`, `InvalidBounds`, `SelfParent`, `MissingParent { node, parent }`,
  `RootCount`, `Unreachable`, `MissingFocused`, `FocusMismatch` (all implement `Display`/`Error`).
* Query helpers (used by the backend and tests): `root()`, `node(id)`, `parent(id)`,
  `children(id)` (iterator), `first_child(id)`, `last_child(id)`, `next_sibling(id)`,
  `previous_sibling(id)`, `focused_node()`.
* `hit_test(x, y)` returns the deepest node whose bounds contain the client-space point; ties at
  equal depth go to the later node in document order; nodes with empty bounds never match;
  non-finite coordinates return `None`.

### 2.6 `UiaActionRequest`

`{ node_id: u64, action: UiaAction, value: Option<String> }`. `value` is `Some` only for
`SetValue`. Constructors: `new(node_id, action)`, `set_value(node_id, text)`,
`focus(node_id)`.

## 3. Windows bridge: `ochart_platform_windows::UiaBridge`

### 3.1 API

```rust
pub struct UiaBridge { /* runtime + hwnd */ }

impl UiaBridge {
    pub fn attach(hwnd: isize) -> Result<Self, PlatformError>;
    pub fn hwnd(&self) -> isize;
    pub fn update_tree(&self, tree: UiaTree) -> Result<(), PlatformError>;
    pub fn set_tree(&self, tree: UiaTree) -> Result<(), PlatformError>; // alias
    pub fn tree(&self) -> Option<UiaTree>;
    pub fn poll_actions(&self) -> Vec<UiaActionRequest>;
    pub fn detach(self);
}
```

* `attach` checks the handle is a live window (`NotFound` otherwise) and that its class is
  `OChartWindow` (`Unsupported` for foreign windows, whose window procedure would not route
  `WM_GETOBJECT` to the bridge). A second bridge on the same window is rejected with
  `InvalidArgument` until the first one is dropped or detached. Dropping the bridge (or calling
  `detach`) stops new `WM_GETOBJECT` answers; providers already handed out keep their own `Arc` to
  the runtime and remain usable while the window lives. The registry keeps a weak record of every
  runtime created for an `HWND` independently of the attached bridge, so `WM_NCDESTROY` marks all
  of them destroyed — including runtimes whose bridge was dropped or detached before the window —
  and removes the handle entry so a reused handle can never resolve to a stale bridge or revive an
  old runtime.
* `update_tree` / `set_tree` validate the tree first (`InvalidArgument` with the validation message
  on failure, leaving the previous tree untouched) and then replace it.
* `poll_actions` drains queued requests in arrival order. Requests are produced on whichever thread
  UIA calls the provider from; the queue is a `Mutex<VecDeque<_>>`.
* `tree()` returns a snapshot clone of the current tree.
* `UiaBridge` is `Send + Sync`; all COM state lives behind atomic reference counts and locks.

### 3.2 Window message handling

`window_proc` in `crates/ochart-platform-windows/src/window.rs` handles `WM_GETOBJECT` before the
default arm:

* `lParam == UiaRootObjectId` (-25) on a window with an attached bridge that has a tree: a fresh
  root provider is created and passed to `UiaReturnRawElementProvider(hwnd, wParam, lParam, &provider)`;
  its `LRESULT` is returned to Windows.
* Every other `WM_GETOBJECT` (`OBJID_CLIENT` and other MSAA object ids), windows without a bridge
  or bridges without a tree fall through to `DefWindowProcW` unchanged.
* The interception runs inside `catch_unwind` and returns `None` on panic, so the window procedure
  falls back to `DefWindowProcW` instead of unwinding across FFI.
* `WM_NCDESTROY` calls `uia::on_window_destroyed(hwnd)` before clearing `GWLP_USERDATA`.
* No window subclassing is used and no other window message changes behaviour; `WindowsWindow` and
  `NativeWindow` APIs are unchanged.

### 3.3 COM provider objects

Each node is represented by a reference-counted `ProviderObject` that holds the shared runtime and
the node id. It exposes seven interface heads (each head is a pointer to its own vtable; the
canonical `IUnknown` pointer is the first head). Every HRESULT-returning vtable entry point
(including `IUnknown::QueryInterface`) wraps its body in `catch_unwind` and returns `E_FAIL` on
panic; `IUnknown::AddRef` and `Release` are panic-free by construction and intentionally not
wrapped (see Panic policy below).

| Interface | Handed out when | Notes |
|---|---|---|
| `IRawElementProviderSimple` | always | `ProviderOptions = ProviderOptions_ServerSideProvider`; `GetPatternProvider`; `GetPropertyValue`; `HostRawElementProvider` (root only, via `UiaHostProviderFromHwnd`). |
| `IRawElementProviderFragment` | always | `Navigate`, `GetRuntimeId`, `BoundingRectangle`, `GetEmbeddedFragmentRoots` (empty), `SetFocus`, `FragmentRoot`. |
| `IRawElementProviderFragmentRoot` | root node only | `ElementProviderFromPoint`, `GetFocus`. |
| `IInvokeProvider` | `supports_invoke()` | `Invoke` queues `UiaAction::Invoke`. |
| `IToggleProvider` | `supports_toggle()` | `Toggle` queues `UiaAction::Toggle`; `ToggleState` from `checked` (On / Off / Indeterminate). |
| `ISelectionItemProvider` | `supports_selection_item()` | `Select` queues `UiaAction::Select`; `IsSelected` from `selected`; `SelectionContainer` returns the parent node; `AddToSelection` / `RemoveFromSelection` return `UIA_E_INVALIDOPERATION` (single selection). |
| `IValueProvider` | `supports_value()` | `Value` returns the node's value text; `IsReadOnly` from `value_is_read_only()`; `SetValue` queues `UiaActionRequest::set_value`. |

`QueryInterface` always serves `IUnknown` (canonical head), `IRawElementProviderSimple` and
`IRawElementProviderFragment`, even after the window is destroyed, so UIA can still release the
object cleanly. It serves `IRawElementProviderFragmentRoot` only on the current root node of a live
window, and the four pattern interfaces only while the window is alive and the node currently
supports the pattern. Unknown IIDs, `IRawElementProviderFragmentRoot` on non-root or destroyed
nodes, and pattern interfaces on unsupported, removed or destroyed nodes return `E_NOINTERFACE`.
`AddRef`/`Release` use an `AtomicU32`; the object is freed when the count reaches zero.

**Live reads, no snapshots.** Providers read the runtime's current tree on every call. A provider
obtained before `update_tree` sees the new tree; a node removed from the tree yields
`UIA_E_ELEMENTNOTAVAILABLE` from property reads, `GetPatternProvider` and pattern calls; a node
that loses an action returns `UIA_E_NOTSUPPORTED` from the existing pattern interface.

**Destroyed window.** On `WM_NCDESTROY`, `on_window_destroyed` removes the handle entry and sets
the `destroyed` flag on every runtime recorded for that `HWND` (attached or detached, as long as a
provider or caller still holds an `Arc` to it); provider liveness is that flag plus `IsWindow`, so
a provider kept alive past destruction — even one whose bridge was dropped before the window —
cannot be revived if Windows reuses the HWND value. The registry keeps weak runtime records per
`HWND` separately from the attached bridge exactly for this. Once the window is gone, the object
stays a valid COM object for the three base interfaces above and
`ProviderOptions` still returns `ServerSideProvider`, but every data call returns
`UIA_E_ELEMENTNOTAVAILABLE`: `GetPropertyValue`, `GetPatternProvider`, `HostRawElementProvider`,
`IRawElementProviderFragment::{Navigate, GetRuntimeId, BoundingRectangle, GetEmbeddedFragmentRoots,
SetFocus, FragmentRoot}`, `IRawElementProviderFragmentRoot::{GetFocus, ElementProviderFromPoint}`
and every pattern method (`Invoke`, `Toggle`, `ToggleState`, `Select`, `IsSelected`,
`SelectionContainer`, `SetValue`, `Value`, `IsReadOnly`). `QueryInterface` for
`IRawElementProviderFragmentRoot` and the pattern interfaces returns `E_NOINTERFACE`. The unit
tests `providers_report_element_not_available_after_window_destroyed`,
`providers_outliving_a_dropped_bridge_observe_window_destruction` (provider outlives a dropped
bridge and the window is then destroyed) and `destroyed_runtime_rejects_a_reused_window_handle` (a
destroyed runtime bound to a live HWND reports not-alive) lock this behaviour.

**Panic policy.** Every HRESULT-returning vtable entry point, including
`IUnknown::QueryInterface`, wraps its body in `catch_unwind` and returns `E_FAIL` on panic.
`IUnknown::AddRef` and `Release` return `u32`, cannot report `E_FAIL`, and are panic-free by
construction (null check, atomic refcount update, and `Box` deallocation of fields that do not
panic when the last reference is dropped), so they are not wrapped.

**Threading.** UIA may call providers from any thread. The tree is behind `RwLock<Option<UiaTree>>`
and the action queue behind `Mutex<VecDeque<_>>`; both locks are released before any UIA or Win32
call, so UIA re-entry cannot deadlock. Poisoned locks are recovered via `into_inner()`.

### 3.4 Properties served by `GetPropertyValue`

| UIA property | Value |
|---|---|
| `UIA_ControlTypePropertyId` | control type id from the role table below |
| `UIA_NamePropertyId` | `node.name` (BSTR) |
| `UIA_HelpTextPropertyId`, `UIA_FullDescriptionPropertyId` | `node.description` when present |
| `UIA_IsEnabledPropertyId` | `node.enabled` |
| `UIA_IsKeyboardFocusablePropertyId` | `node.focusable` |
| `UIA_HasKeyboardFocusPropertyId` | `node.focused` |
| `UIA_IsOffscreenPropertyId` | true when bounds are empty/invalid or the window is hidden; after window destruction `GetPropertyValue` returns `UIA_E_ELEMENTNOTAVAILABLE` before this property is evaluated |
| `UIA_BoundingRectanglePropertyId` | `VT_ARRAY \| VT_R8` of four doubles: client bounds converted to physical **screen** pixels with `ClientToScreen`; zeros when offscreen; after window destruction `GetPropertyValue` returns `UIA_E_ELEMENTNOTAVAILABLE` |
| `UIA_IsControlElementPropertyId`, `UIA_IsContentElementPropertyId` | true |
| `UIA_ValueValuePropertyId` | `node.value` when present |
| `UIA_ValueIsReadOnlyPropertyId` | `value_is_read_only()` |
| `UIA_IsInvokePatternAvailablePropertyId`, `UIA_IsValuePatternAvailablePropertyId`, `UIA_IsTogglePatternAvailablePropertyId`, `UIA_IsSelectionItemPatternAvailablePropertyId` | pattern support booleans |
| `UIA_ToggleToggleStatePropertyId` | 1 On / 0 Off / 2 Indeterminate from `checked` |
| `UIA_SelectionItemIsSelectedPropertyId` | `selected.unwrap_or(false)` |
| `UIA_IsDialogPropertyId` | true only for `UiaRole::Dialog` |
| anything else | `UiaGetReservedNotSupportedValue()` wrapped as `VT_UNKNOWN` |

`ProviderOptions` writes `ProviderOptions_ServerSideProvider` (2).

**Role to control type:**

| `UiaRole` | UIA control type | id |
|---|---|---|
| `Window`, `Dialog` | `UIA_WindowControlTypeId` | 50032 |
| `Group` | `UIA_GroupControlTypeId` | 50026 |
| `Button` | `UIA_ButtonControlTypeId` | 50000 |
| `TextInput` | `UIA_EditControlTypeId` | 50004 |
| `TabList` | `UIA_TabControlTypeId` | 50018 |
| `Tab` | `UIA_TabItemControlTypeId` | 50019 |
| `List` | `UIA_ListControlTypeId` | 50008 |
| `ListItem` | `UIA_ListItemControlTypeId` | 50007 |
| `CheckBox` | `UIA_CheckBoxControlTypeId` | 50002 |
| `Slider` | `UIA_SliderControlTypeId` | 50015 |
| `ComboBox` | `UIA_ComboBoxControlTypeId` | 50003 |
| `Heading`, `Text` | `UIA_TextControlTypeId` | 50020 |
| `RadioButton` | `UIA_RadioButtonControlTypeId` | 50013 |
| `ToolBar` | `UIA_ToolBarControlTypeId` | 50021 |
| `StatusBar` | `UIA_StatusBarControlTypeId` | 50017 |
| `ProgressBar` | `UIA_ProgressBarControlTypeId` | 50012 |
| `Splitter` | `UIA_ThumbControlTypeId` | 50027 |
| `Menu` | `UIA_MenuControlTypeId` | 50009 |
| `MenuItem` | `UIA_MenuItemControlTypeId` | 50011 |
| `Pane` | `UIA_PaneControlTypeId` | 50033 |
| `ToolTip` | `UIA_ToolTipControlTypeId` | 50022 |

### 3.5 Navigation and fragment root

* `Navigate`: `Parent` (null for the root), `FirstChild` / `LastChild`, `NextSibling` /
  `PreviousSibling` follow `UiaTree` document order. No relative element returns `S_OK` with a
  null out pointer; an invalid direction returns `E_INVALIDARG`; a removed node returns
  `UIA_E_ELEMENTNOTAVAILABLE`. Navigation results are handed out as `IRawElementProviderFragment`.
* `GetRuntimeId` returns a `VT_I4` SAFEARRAY `[UiaAppendRuntimeId (3), high 32 bits, low 32 bits]`
  of the `u64` node id, stable across calls and unique per node.
* `FragmentRoot` returns the current root provider (as `IRawElementProviderFragmentRoot`); the
  root's own `Parent` is null.
* `GetFocus` returns the provider of `UiaTree::focused` (null when nothing is focused).
* `ElementProviderFromPoint(x, y)` first checks that `x` and `y` are finite and within the `i32`
  range. Non-finite values (`NaN`, ±infinity) and values outside `i32::MIN..=i32::MAX` return the
  root provider directly, before any float-to-int cast or `ScreenToClient` call. Valid points are
  converted with `ScreenToClient` and passed to `UiaTree::hit_test`; a point outside every node
  also falls back to the root provider. The unit test
  `element_provider_from_point_falls_back_to_root_for_invalid_coordinates` covers both paths.
* `SetFocus`: enabled and focusable nodes queue `UiaActionRequest::focus(node_id)`; disabled nodes
  return `UIA_E_ELEMENTNOTENABLED`; enabled non-focusable nodes return `UIA_E_NOTSUPPORTED`.

### 3.6 Events

After a successful `update_tree` (only when `UiaClientsAreListening()` is true and the window is
alive, wrapped in `catch_unwind`, failures ignored):

* If the focused node changed, `UiaRaiseAutomationEvent(focused_provider,
  UIA_AutomationFocusChangedEventId)` is raised.
* If node ids, parents or document order changed (including the first tree), the root raises
  `UiaRaiseStructureChangedEvent(..., StructureChangeType_ChildrenInvalidated, null, 0)`.

No other events are raised (see limitations).

## 4. Demo example and external verification

The demo window (`examples/uia_demo.rs`) is a real `WindowsWindow` (820x560) with a sample tree:

`Window "OChart UIA Demo" > Button "Save" (focused, Invoke, HelpText "Ctrl+S"), TextInput "Symbol"
(value BTCUSD, SetValue), Text "Ready", CheckBox "Show grid" (On, Toggle), TabList "Settings
sections" > Tab General / Appearance / Alerts (Select, selected state), List "Watchlist" > ListItem
BTCUSDT / ETHUSDT / SOLUSDT (Select, value), ComboBox "Timeframe" (1m, SetValue), disabled Button
"Disabled action" (Invoke).`

It prints `READY HWND=<decimal>`, then one `ACTION node=<id> action=<Invoke|Toggle|Select|SetValue|Focus> value=<text|->`
line per polled request, applies the request to its state, pushes the updated tree and exits on
`WM_CLOSE` or after `--seconds N` (default 20). `cargo run -p ochart-platform-windows --example
uia_demo -- --seconds 60` keeps the window open for manual Inspect / Accessibility Insights /
Narrator checks.

Build and run the external check (from the repository root):

```powershell
cargo build -p ochart-platform-windows --example uia_demo --locked
powershell -NoProfile -ExecutionPolicy Bypass -File crates\ochart-platform-windows\examples\uia_demo_verify.ps1
```

The script starts the demo, obtains the root with `[System.Windows.Automation.AutomationElement]::FromHandle($hwnd)`
from the .NET `UIAutomationClient` assembly, enumerates all descendants with `FindAll(TreeScope.Descendants, TrueCondition)`,
exercises Invoke (`Save`), Value (`Symbol`, `Timeframe`), Toggle (`Show grid`), SelectionItem
(`Appearance` tab, `SOLUSDT` row) and `SetFocus` (`Symbol`), waits for the demo to apply the
requests, re-queries state, checks 23 conditions and closes the window.

Full output recorded on 2026-12-26 (Windows 10 Pro 22H2, Rust 1.100.1 x86_64-pc-windows-gnu, final review-fix commit):

```text
READY line: READY HWND=213650316
ROOT Name=[OChart UIA Demo] Type=[ControlType.Window] Rect=[550,274,820,560] Offscreen=False
PASS: root exposes Window control type and title
DESCENDANTS: 14
  Name=[Save] Type=[ControlType.Button] Enabled=True Focusable=True Focused=True Offscreen=False
  Name=[Symbol] Type=[ControlType.Edit] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Ready] Type=[ControlType.Text] Enabled=True Focusable=False Focused=False Offscreen=False
  Name=[Show grid] Type=[ControlType.CheckBox] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Settings sections] Type=[ControlType.Tab] Enabled=True Focusable=False Focused=False Offscreen=False
  Name=[General] Type=[ControlType.TabItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Appearance] Type=[ControlType.TabItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Alerts] Type=[ControlType.TabItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Watchlist] Type=[ControlType.List] Enabled=True Focusable=False Focused=False Offscreen=False
  Name=[BTCUSDT] Type=[ControlType.ListItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[ETHUSDT] Type=[ControlType.ListItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[SOLUSDT] Type=[ControlType.ListItem] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Timeframe] Type=[ControlType.ComboBox] Enabled=True Focusable=True Focused=False Offscreen=False
  Name=[Disabled action] Type=[ControlType.Button] Enabled=False Focusable=False Focused=False Offscreen=False
PASS: 14 descendant nodes are reachable
PASS: Save button found with Button control type
PASS: Save exposes InvokePattern
SAVE invoked
PASS: Symbol text input found with Edit control type
PASS: Symbol exposes ValuePattern
SYMBOL value before: [BTCUSD] readOnly=False
PASS: Symbol initial value is BTCUSD
PASS: Show grid found with CheckBox control type
GRID toggle state before: On
PASS: Show grid starts On
PASS: Appearance tab found with TabItem control type
PASS: Appearance tab exposes SelectionItemPattern
PASS: Appearance tab starts unselected
PASS: SOLUSDT row found with ListItem control type
PASS: SOLUSDT row starts unselected
PASS: Timeframe found with ComboBox control type
TIMEFRAME value before: [1m]
PASS: Disabled button reports IsEnabled = false
AFTER ACTIONS DESCENDANTS: 14
  Name=[Save] Type=[ControlType.Button] Focused=False
  Name=[Symbol] Type=[ControlType.Edit] Focused=True
  Name=[Saved 1 time(s)] Type=[ControlType.Text] Focused=False
  Name=[Show grid] Type=[ControlType.CheckBox] Focused=False
  Name=[Settings sections] Type=[ControlType.Tab] Focused=False
  Name=[General] Type=[ControlType.TabItem] Focused=False
  Name=[Appearance] Type=[ControlType.TabItem] Focused=False
  Name=[Alerts] Type=[ControlType.TabItem] Focused=False
  Name=[Watchlist] Type=[ControlType.List] Focused=False
  Name=[BTCUSDT] Type=[ControlType.ListItem] Focused=False
  Name=[ETHUSDT] Type=[ControlType.ListItem] Focused=False
  Name=[SOLUSDT] Type=[ControlType.ListItem] Focused=False
  Name=[Timeframe] Type=[ControlType.ComboBox] Focused=False
  Name=[Disabled action] Type=[ControlType.Button] Focused=False
SYMBOL value after: [ETHUSDT] focused=True
PASS: SetValue delivered to the app and re-read as ETHUSDT
PASS: SetFocus delivered to the app (Symbol reports focus)
GRID toggle state after: Off
PASS: Toggle delivered (Show grid is Off)
PASS: Tab Select delivered (Appearance selected)
PASS: List Select delivered (SOLUSDT selected)
TIMEFRAME value after: [5m]
PASS: ComboBox SetValue delivered (5m)
PASS: Invoke delivered (status text is now Saved 1 time(s))
--- DEMO STDOUT ---
ACTION node=2 action=Focus value=-
ACTION node=2 action=Invoke value=-
ACTION node=3 action=Focus value=-
ACTION node=3 action=SetValue value=ETHUSDT
ACTION node=5 action=Focus value=-
ACTION node=5 action=Toggle value=-
ACTION node=8 action=Focus value=-
ACTION node=8 action=Select value=-
ACTION node=13 action=Focus value=-
ACTION node=13 action=Select value=-
ACTION node=14 action=Focus value=-
ACTION node=14 action=SetValue value=5m
ACTION node=3 action=Focus value=-
EXIT actions=13 saves=1

EXITCODE: 0
FAILURES: 0
```

(The demo node ids: 2 Save, 3 Symbol, 5 Show grid, 8 Appearance tab, 13 SOLUSDT row, 14 Timeframe.
UIA's managed clients call `SetFocus` before Invoke / Value.SetValue / Toggle / Select, which is why
`Focus` requests appear next to each pattern call; the final `Focus` on node 3 comes from the
explicit `SetFocus()`.)

The focus, structure-changed and property-changed events are raised best-effort behind
`UiaClientsAreListening()`; the managed client test exercises the read/pattern path and does not
assert on event delivery.

## 5. Wiring the bridge into the app (implemented in `apps/ochart`)

1. **Flatten the semantics tree.** Recursively walk `UiOutput::semantics` (`SemanticsNode`) and
   emit one `UiaNode` per semantics node in depth-first pre-order:

   | `ochart_ui::semantics` | `UiaNode` |
   |---|---|
   | `id` (`Id`) | `id = id.raw()` |
   | parent node | `parent = Some(parent_id)` (`None` for the root) |
   | `role` | `UiaRole` of the same name (`Group`, `Window`, `Dialog`, `Button`, `CheckBox`, `RadioButton`, `TabList`, `Tab`, `TextInput`, `ComboBox`, `List`, `ListItem`, `ToolTip`, `Text`, `Heading`, `Slider`, `ProgressBar`, `ToolBar`, `StatusBar`, `Splitter`, `Menu`, `MenuItem`, `Pane`) |
   | `name` | `name` |
   | `value` | `value` |
   | `description` | `description` |
   | `bounds` (physical client px) | `UiaRect { x: bounds.x, y: bounds.y, width: bounds.w, height: bounds.h }` |
   | `state` `DISABLED` | `enabled = !state.contains(DISABLED)` |
   | `state` `FOCUSABLE` / `FOCUSED` | `focusable` / `focused` |
   | `state` `SELECTED` | `selected = Some(state.contains(SELECTED))` |
   | `state` `CHECKED` / `MIXED` (toggle/check roles only) | `checked = Some(state.contains(CHECKED))`, or `None` when `MIXED`; leave `checked = None` for roles without a checked state |
   | `actions` `Invoke` / `Toggle` / `Select` / `SetValue` | the matching `UiaAction` (`Focus` is implicit) |
   | root node | `focused = Some(focused_id)` via `UiaTree::with_focused` (or let the node flags derive it in `UiaTree::new`) |

   Other toolkit state flags (`EXPANDED`, `PRESSED`, `READONLY`, `REQUIRED`, `INVALID`, `BUSY`,
   `MODAL`, live-region flags) and other actions (`Expand`, `Collapse`, `Increment`, `Decrement`,
   `Scroll`, `ShowContextMenu`, `Realize`) are not projected yet; the existing vocabulary is
   forward-compatible. A disabled node should keep its advertised actions; invoking them returns
   `UIA_E_ELEMENTNOTENABLED` so screen readers can explain why nothing happened.
2. **Attach once** after creating the window: `let bridge = UiaBridge::attach(window.raw_handle())?;`.
   Keep the bridge alive as long as the window's UI loop runs; drop it before dropping the window
   (or let `WM_NCDESTROY` clean the registry).
3. **Push the tree when it changes** (after layout, scroll, splitter drag, DPI change, dialog
   open/close, focus/selection/toggle/value changes). Projecting every frame is allowed but
   wasteful; compare the flattened `UiaTree` with the previous one (or the semantics revision) and
   call `bridge.update_tree(tree)` only when it differs. A validation error is a bug in the
   projection, not something to ignore.
4. **Poll actions on the UI thread** after `window.pump_events()` (and before rendering the next
   frame). Each request names a semantics node id and an action; map it to the same command the
   pointer/keyboard path uses, then let the normal state update recompute the semantics tree and
   push it back:

   | `UiaActionRequest` | App behaviour |
   |---|---|
   | `Invoke` | activate the control (button click, menu item, default action) |
   | `Toggle` | flip checkbox / switch / toggle button |
   | `Select` | select tab or list row (single selection) |
   | `SetValue { value }` | replace the field text (validate and commit as if typed); the provider's `Value` already returns the new text after the next `update_tree` |
   | `Focus` | move keyboard focus to that widget (restore/focus-trap rules still apply) |

   Ignore requests whose node id is no longer present in the current tree (stale client action).

### 5.1 App implementation (2026-12-26)

| Piece | Where | Behaviour |
|---|---|---|
| Projection | `apps/ochart/src/uia_app.rs` (`project_semantics`, `project_output`) | Depth-first pre-order flatten of `UiOutput::semantics` into one `UiaNode` per `SemanticsNode` with `id = Id::raw()`, parent ids, role map, name, value, description, sanitized physical-client bounds, `enabled = !DISABLED`, `focusable`, `focused`, `selected = Some(SELECTED)`, tri-state `checked` on checkbox/radio roles (`MIXED` -> indeterminate), and actions mapped from `Invoke/Toggle/Select/SetValue`. The tree is validated with `UiaTree::validate`; multiple roots would be wrapped in a synthetic Window root. The webhook secret field is a masked input: its `value`/`SemanticsNode.value` contains only `•` mask bullets while editing (the plaintext draft never reaches the display list, semantics or UIA `Value`; `AlertEditorState`'s `Debug` redacts it). |
| Per-frame refresh | `App::frame_inner` | Projects the rendered frame into `App::last_uia_tree`. `App::take_uia_update()` returns the tree only when it differs from the last one handed to the bridge, so the window loop pushes on change (focus, selection, dialogs, text, layout, DPI). |
| Attach and lifetime | `apps/ochart/src/gfx_loop.rs` (`run_gui`, `run_smoke_inner`) | `UiaBridge::attach(window.raw_handle())` right after window creation; the bridge is declared after `window` so it is dropped before the window (and explicitly dropped before `app.shutdown()` in smoke). An attach failure is recorded in the local error log and the app keeps running without UIA. |
| Poll and dispatch | `gfx_loop.rs` loop + `App::dispatch_uia_request` | Each iteration polls `bridge.poll_actions()` after `pump_events()` and dispatches into the app before the next frame: `Invoke` -> `UiAction::Clicked`; `Toggle` -> `UiAction::Toggled` with the inverted `checked` state; `SetValue` -> `UiAction::TextChanged` (rejected on disabled/read-only nodes); `Select` -> `UiAction::TabSelected` for the Alerts tab strip (parent `TabList`, index in document order) or `UiAction::ListSelected` for watchlist list rows (virtual-list row index resolved from the `item#N` child id by an allocation-free FNV-1a scan capped at the watchlist length and stopping at the first match, so rows beyond 5000 still resolve and no per-row strings are allocated); other lists return `false`. `Focus` -> queued focus request. Stale/unknown/disabled/unsupported requests return `false` without side effects. |
| Focus requests | `App::run_pending_uia_focus` | The toolkit has no public focus setter, so a `Focus` request from UIA is fulfilled at the start of the next `App::frame` by cycling the toolkit's own focus order with synthetic `Tab` keys (bounded to 256 steps) until the target widget holds focus; modal focus traps apply automatically. If the target is unreachable the cycle stops on the first repeated focus. |
| Headless testability | `apps/ochart/tests/uia_flows.rs` | Projects frames headlessly, dispatches requests through `App::dispatch_uia_request` and asserts state + re-projected semantics (no window required). |

```rust
// Equivalent of the window loop now implemented in gfx_loop.rs.
let uia = UiaBridge::attach(window.raw_handle()); // declared after `window` (dropped first)
loop {
    let events = window.pump_events();
    if let Some(bridge) = &uia {
        for request in bridge.poll_actions() {
            app.dispatch_uia_request(request); // Invoke/Toggle/Select/SetValue/Focus
        }
    }
    let output = app.frame(&events, now, &mut text);
    if let Some(tree) = app.take_uia_update()
        && let Some(bridge) = &uia
    {
        bridge.update_tree(tree)?;
    }
    render(&output);
}
```

**Opt-in manual check:** the provider itself is verified externally by the platform crate demo
(section 4). For the full app, run `cargo run --release -p ochart` and inspect the window with
Accessibility Insights for Windows or Narrator (names/roles of the top bar, watchlist rows,
Settings and Alerts controls; Invoke a button, toggle Alert sound, SetValue on the symbol
search, Select a watchlist row or the Alerts History tab, Focus a control). This manual pass is
also part of the release checklist in [docs/testing.md](testing.md) and **has not been run yet**
on the merged reference machine; the headless dispatch tests cover the same code paths in the
automated gate.

## 6. Tests

* `crates/ochart-platform/src/uia.rs`: 10 unit tests for rect validation/containment, role and
  action names, builders, pattern-support rules, tree construction and focus normalisation,
  validation errors (empty, duplicates, invalid bounds, missing parent, self parent, root count,
  unreachable cycle, focus mismatches), navigation helpers, hit testing and action requests.
* `crates/ochart-platform-windows/src/uia.rs`: 16 unit tests covering attach validation (zero,
  bogus, duplicate, re-attach, window destroyed), tree replacement and rejection, every property
  and control type, provider options and host provider, Invoke / Value / Toggle / SelectionItem
  pattern calls and error codes (disabled, read-only, null input, overlong input capping, removed
  action, removed node), QI/AddRef/Release edge cases, navigation in every direction, FragmentRoot,
  GetFocus, ElementProviderFromPoint (node, nested tab, fallback, non-finite and out-of-range
  coordinates), SetFocus, RuntimeId stability and full 64-bit encoding, live provider reads after
  `update_tree`, every documented destroyed-window result (base QI stays `S_OK`, pattern and
  FragmentRoot QI return `E_NOINTERFACE`, `ProviderOptions` still answers, all simple/fragment/pattern
  data calls return `UIA_E_ELEMENTNOTAVAILABLE`), a provider outliving a bridge that was dropped
  before `WM_NCDESTROY`, a destroyed runtime bound to a live (reused) HWND reporting not-alive, and
  the `WM_GETOBJECT` routing decision.
  Every production and test `unsafe` block carries its own `// SAFETY:` comment; the test helper
  `vtbl_of` and the production helper `read_pcwstr` are `unsafe fn` with `# Safety` contracts
  documented at the declaration and `// SAFETY:` at every call site. Tests that create real windows share
  `tests::window_test_lock()` so focus messages from one test's window cannot corrupt another
  test's event-sequence assertions (existing window tests take the same lock).
* External check: `examples/uia_demo_verify.ps1` (section 4).
* App wiring (`apps/ochart/tests/uia_flows.rs`, 6 tests): semantics -> `UiaTree` projection
  (roles, names, values, bounds in physical pixels, states, actions, one node per semantics node,
  `take_uia_update` dedupe, disabled buttons keep actions), `Invoke` on top-bar and dialog
  buttons (Settings, Alerts, New rule, Save), `SetValue` on the symbol search and alert level
  draft, `Toggle` on Settings switches (magnet, sound), `Select` on the Alerts tab strip
  (Rules/History/Notifications) and a watchlist row (switches the active pane's symbol),
  `Focus` on shell and modal widgets, rejection of stale/disabled/unsupported requests, and an allocation-free virtual-list item index lookup beyond 5,000 realizations with a cap.
  Run with `cargo test -p ochart --test uia_flows --locked`.

Recorded results (2026-12-26):

```text
cargo test -p ochart-platform -p ochart-platform-windows --locked
  ochart-platform:         15 passed; 0 failed
  ochart-platform-windows: 33 passed; 0 failed; 1 ignored (desktop notification, pre-existing)
  doc-tests:               0 passed; 0 failed each
```

## 7. Limitations and follow-ups

* **Patterns not implemented:** `IRangeValueProvider` (sliders, splitters, progress),
  `IExpandCollapseProvider` (combo boxes, menus), `ISelectionProvider` on list/tab containers,
  `IScrollProvider` / `IVirtualizedItemProvider`, `ITextProvider`, `IWindowProvider` (modal state,
  transforms), `IValueProvider` on legacy spreadsheets, and MSAA (`IAccessible`). Sliders expose
  only role and value text today; combo boxes expose a read-only or editable value, not a list of
  options.
* **No `AutomationId`, `ClassName`, `FrameworkId`, `LocalizedControlType`, `ProcessId`,
  `AcceleratorKey`, `AccessKey` or `HeadingLevel` properties.** They return the reserved
  "not supported" value; UIA falls back to its own defaults (for example a generic localized
  control type). The test clients identify elements by Name and ControlType.
* **No property-changed events, no live regions.** Only focus-changed and whole-subtree
  structure-invalidated events are raised. Value/name/toggle/selection changes are visible to a
  client that re-queries or uses cached accessors that fetch on demand; Narrator announcements
  for live regions and value changes need `UiaRaiseAutomationPropertyChangedEvent` /
  `UiaRaiseNotificationEvent` in a follow-up.
* **Virtualization:** the app must include the realized rows/items in `UiaTree`; the bridge does
  not realize virtualized items on demand. The Phase A watchlist already emits visible rows only.
* **Single selection only:** `AddToSelection` and `RemoveFromSelection` return
  `UIA_E_INVALIDOPERATION`. `SelectionContainer` returns the parent provider from the tree.
* **Window support:** `UiaBridge::attach` works only with windows created by `WindowsWindow` /
  `NativeWindow` (class `OChartWindow`), one bridge per window. It does not provide MSAA for
  non-WindowsWindow handles.
* **Bounds:** client bounds are converted to screen pixels with `ClientToScreen` at query time;
  offscreen elements (empty bounds, hidden window) report a zero rectangle and `IsOffscreen = true`.
  Once the window is destroyed, property reads and the fragment `BoundingRectangle` call return
  `UIA_E_ELEMENTNOTAVAILABLE` instead (section 3.3). The bridge does not clip against monitor
  bounds or occluding windows. The root node rectangle is whatever the app puts in the tree
  (normally the client area); the non-client window frame/caption is not included.
* **Input hardening:** `SetValue` reads at most 16,384 UTF-16 code units and converts lossily;
  a null string returns `E_INVALIDARG`. All external strings are copied before returning to the
  app; `UiaTree` validation rejects non-finite/negative bounds.
* **Events depend on `UiaClientsAreListening()`** and are best-effort; failures are ignored.
* **Docs:** `docs/accessibility.md` and `docs/platform.md` describe the bridge as implemented in
  the platform crates and point here; `docs/user-guide.md`, `docs/accessibility.md` and
  `docs/testing.md` record the app-side wiring (section 5.1). The workspace-root `index.md`
  registry rows for the new files are local-only and maintained by the lead at landing.
* **App-side projection gaps:** the toolkit semantics tree is projected per frame, so the UIA
  tree only contains controls that are currently realized (virtualized watchlist rows that are
  scrolled out do not exist as nodes; virtual-list selection resolves `item#N` ids). The chart
  canvas, crosshair and drawings are still not UI Automation elements, and keyboard chart
  crosshair navigation remains a follow-up.
