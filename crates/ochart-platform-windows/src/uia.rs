//! Windows UI Automation provider bridge.
//!
//! [UiaBridge] attaches to a [WindowsWindow](crate::WindowsWindow) handle, projects the
//! OS-agnostic [ochart_platform::uia::UiaTree] onto server-side UI Automation providers and
//! turns client pattern calls (Invoke, Toggle, Select, SetValue, SetFocus) into plain
//! [UiaActionRequest] values for the application to poll.
//!
//! # Design
//!
//! * The window procedure intercepts WM_GETOBJECT with lParam == UiaRootObjectId and answers
//!   with UiaReturnRawElementProvider; every other object request falls back to
//!   DefWindowProcW.
//! * Providers are small COM objects (hand-written vtables; the windows proc-macro feature is
//!   not enabled because it would add a second syn major version) that only hold the shared
//!   runtime plus a node id. Every property is read from the current tree, so a provider
//!   obtained before an update observes the update and a removed node reports
//!   UIA_E_ELEMENTNOTAVAILABLE.
//! * Every HRESULT-returning vtable entry point (including IUnknown::QueryInterface) wraps its
//!   body in catch_unwind and returns E_FAIL on panic; IUnknown::AddRef and Release return u32,
//!   cannot report E_FAIL and are panic-free by construction (null check, atomic refcount update
//!   and Box deallocation when the last reference is released). Unknown interfaces return
//!   E_NOINTERFACE.
//! * After the window is destroyed, providers stay valid COM objects for IUnknown,
//!   IRawElementProviderSimple and IRawElementProviderFragment, but every data/pattern call
//!   reports UIA_E_ELEMENTNOTAVAILABLE and pattern/FragmentRoot QueryInterface calls return
//!   E_NOINTERFACE.

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock, Weak};

use ochart_platform::uia::{UiaAction, UiaActionRequest, UiaNode, UiaRole, UiaTree};
use ochart_platform::{PlatformError, PlatformErrorKind};
use windows::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, HWND, LPARAM, LRESULT, POINT,
    S_OK, VARIANT_BOOL, WPARAM,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_ARRAY, VT_BOOL, VT_BSTR, VT_I4,
    VT_R8, VT_UNKNOWN,
};
use windows::Win32::UI::Accessibility::{
    IInvokeProvider, IInvokeProvider_Vtbl, IRawElementProviderFragment,
    IRawElementProviderFragment_Vtbl, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Vtbl, IRawElementProviderSimple,
    IRawElementProviderSimple_Vtbl, ISelectionItemProvider, ISelectionItemProvider_Vtbl,
    IToggleProvider, IToggleProvider_Vtbl, IValueProvider, IValueProvider_Vtbl, NavigateDirection,
    NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_NextSibling,
    NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
    ProviderOptions_ServerSideProvider, StructureChangeType_ChildrenInvalidated, ToggleState,
    ToggleState_Indeterminate, ToggleState_Off, ToggleState_On, UIA_AutomationFocusChangedEventId,
    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
    UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION, UIA_E_NOTSUPPORTED, UIA_EVENT_ID,
    UIA_EditControlTypeId, UIA_FullDescriptionPropertyId, UIA_GroupControlTypeId,
    UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId, UIA_InvokePatternId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsDialogPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId, UIA_ListControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuControlTypeId, UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID, UIA_PaneControlTypeId, UIA_ProgressBarControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_StatusBarControlTypeId,
    UIA_TabControlTypeId, UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_ThumbControlTypeId,
    UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId, UIA_ToolBarControlTypeId,
    UIA_ToolTipControlTypeId, UIA_ValueIsReadOnlyPropertyId, UIA_ValuePatternId,
    UIA_ValueValuePropertyId, UIA_WindowControlTypeId, UiaAppendRuntimeId, UiaClientsAreListening,
    UiaGetReservedNotSupportedValue, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaRaiseStructureChangedEvent, UiaRect as WinUiaRect, UiaReturnRawElementProvider,
    UiaRootObjectId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, IsWindow, IsWindowVisible};
use windows::core::{BOOL, BSTR, GUID, HRESULT, IUnknown, Interface, PCWSTR};

use crate::window::CLASS_NAME_TEXT;

/// Maximum number of UTF-16 code units read from a SetValue string (untrusted external input).
const MAX_SET_VALUE_UNITS: usize = 16 * 1024;

// ---------------------------------------------------------------------------------------------
// Shared runtime and bridge
// ---------------------------------------------------------------------------------------------

/// State shared by one bridge and every COM provider object created for it.
struct UiaRuntime {
    hwnd: isize,
    /// Set by WM_NCDESTROY (on_window_destroyed). Once set, providers never treat the runtime as
    /// alive again, even if Windows later reuses the same HWND value for a new window.
    destroyed: AtomicBool,
    tree: RwLock<Option<UiaTree>>,
    actions: Mutex<VecDeque<UiaActionRequest>>,
}

impl UiaRuntime {
    fn new(hwnd: isize) -> Self {
        Self {
            hwnd,
            destroyed: AtomicBool::new(false),
            tree: RwLock::new(None),
            actions: Mutex::new(VecDeque::new()),
        }
    }

    /// Marks the runtime destroyed (called from WM_NCDESTROY).
    fn mark_destroyed(&self) {
        self.destroyed.store(true, Ordering::Release);
    }

    /// True once WM_NCDESTROY has marked this runtime destroyed.
    #[cfg(test)]
    fn is_destroyed(&self) -> bool {
        self.destroyed.load(Ordering::Acquire)
    }

    /// Returns the live window handle, or None once the window has been destroyed or hidden
    /// from the registry by WM_NCDESTROY. The destroyed flag guards against HWND reuse.
    fn hwnd(&self) -> Option<HWND> {
        if self.destroyed.load(Ordering::Acquire) {
            return None;
        }
        let handle = HWND(self.hwnd as *mut c_void);
        // SAFETY: IsWindow accepts any handle value and returns FALSE for destroyed windows.
        unsafe { IsWindow(Some(handle)) }
            .as_bool()
            .then_some(handle)
    }

    fn tree_snapshot(&self) -> Option<UiaTree> {
        self.tree
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn root_id(&self) -> Option<u64> {
        self.with_tree(|tree| tree.root().map(|node| node.id))?
    }

    fn is_root(&self, node_id: u64) -> bool {
        self.root_id() == Some(node_id)
    }

    fn with_tree<R>(&self, read: impl FnOnce(&UiaTree) -> R) -> Option<R> {
        let guard = self.tree.read().unwrap_or_else(PoisonError::into_inner);
        guard.as_ref().map(read)
    }

    fn with_node<R>(&self, node_id: u64, read: impl FnOnce(&UiaTree, &UiaNode) -> R) -> Option<R> {
        self.with_tree(|tree| tree.node(node_id).map(|node| read(tree, node)))?
    }

    fn push_action(&self, request: UiaActionRequest) {
        self.actions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(request);
    }

    fn drain_actions(&self) -> Vec<UiaActionRequest> {
        let mut queue = self.actions.lock().unwrap_or_else(PoisonError::into_inner);
        queue.drain(..).collect()
    }
}

/// Per-window registry state.
#[derive(Default)]
struct RegistryEntry {
    /// Runtime of the currently attached bridge, if any. WM_GETOBJECT answers only from this.
    attached: Option<Weak<UiaRuntime>>,
    /// Weak records of every runtime created for this HWND. They are kept until WM_NCDESTROY so
    /// a bridge dropped or detached before the window cannot hide the destruction notification
    /// from providers that still hold an Arc to the runtime.
    runtimes: Vec<Weak<UiaRuntime>>,
}

/// Window registry keyed by HWND. Provider objects hold strong references to their runtime, so
/// they keep working after the bridge itself is dropped; the weak records above let
/// on_window_destroyed mark every such runtime destroyed.
static REGISTRY: LazyLock<Mutex<HashMap<isize, RegistryEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn register_bridge(hwnd: isize, runtime: &Arc<UiaRuntime>) -> Result<(), PlatformError> {
    let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = registry.entry(hwnd).or_default();
    entry.runtimes.retain(|weak| weak.strong_count() > 0);
    if entry
        .attached
        .as_ref()
        .is_some_and(|weak| weak.strong_count() > 0)
    {
        return Err(PlatformError::invalid_argument(
            "a UI Automation bridge is already attached to this window",
        ));
    }
    entry.attached = Some(Arc::downgrade(runtime));
    entry.runtimes.push(Arc::downgrade(runtime));
    Ok(())
}

fn unregister_bridge(hwnd: isize, runtime: &Arc<UiaRuntime>) {
    let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = registry.get_mut(&hwnd) else {
        return;
    };
    let same_runtime = entry
        .attached
        .as_ref()
        .is_some_and(|weak| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(runtime)));
    if same_runtime {
        entry.attached = None;
    }
    // Keep live weak records for WM_NCDESTROY; drop only records whose runtime is already gone.
    entry.runtimes.retain(|weak| weak.strong_count() > 0);
    if entry.attached.is_none() && entry.runtimes.is_empty() {
        registry.remove(&hwnd);
    }
}

fn lookup_runtime(hwnd: isize) -> Option<Arc<UiaRuntime>> {
    REGISTRY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&hwnd)?
        .attached
        .as_ref()?
        .upgrade()
}

/// Called from the window procedure on WM_GETOBJECT.
///
/// Returns Some(result) when the message was a UI Automation root request for a bridge that
/// has a tree; None tells the window procedure to fall back to DefWindowProcW (foreign object
/// ids, windows without a bridge, bridges without a tree, or an internal failure).
pub(crate) fn handle_wm_getobject(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    // Never let a panic unwind through the window procedure.
    catch_unwind(AssertUnwindSafe(|| {
        answer_uia_root_request(hwnd, wparam, lparam)
    }))
    .ok()
    .flatten()
}

fn answer_uia_root_request(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let runtime = lookup_runtime(hwnd.0 as isize)?;
    let root_id = runtime.root_id()?;
    let raw = create_provider(&runtime, root_id, SIMPLE_HEAD);
    // SAFETY: create_provider returned a fresh owned IRawElementProviderSimple reference.
    let provider = unsafe { IRawElementProviderSimple::from_raw(raw) };
    // SAFETY: hwnd is live because we are inside its window procedure; wparam and lparam are the
    // WM_GETOBJECT parameters; provider stays valid for the call and UIA retains its own reference.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// Called from the window procedure on WM_NCDESTROY so a destroyed handle never resolves to a
/// stale bridge if Windows reuses the handle value, and so every provider still holding an Arc to
/// the runtime observes the window as destroyed.
pub(crate) fn on_window_destroyed(hwnd: HWND) {
    let removed = {
        let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
        registry.remove(&(hwnd.0 as isize))
    };
    let Some(entry) = removed else {
        return;
    };
    // Mark every runtime ever created for this HWND, including runtimes whose bridge was dropped
    // or detached before the window (providers may still hold an Arc to them).
    let runtimes = entry
        .runtimes
        .into_iter()
        .chain(entry.attached)
        .filter_map(|weak| weak.upgrade());
    for runtime in runtimes {
        runtime.mark_destroyed();
    }
}

/// UI Automation bridge for one OChart window.
///
/// Attach after creating the [WindowsWindow](crate::WindowsWindow), feed it the current
/// semantic tree with [update_tree](Self::update_tree) whenever layout, state or focus
/// changes, and drain [poll_actions](Self::poll_actions) on the UI thread to execute requests
/// coming from screen readers and UIA clients. Dropping the bridge detaches it.
pub struct UiaBridge {
    runtime: Arc<UiaRuntime>,
    hwnd: isize,
}

impl UiaBridge {
    /// Attaches a bridge to a live window created by [WindowsWindow](crate::WindowsWindow) or
    /// [NativeWindow](crate::NativeWindow).
    ///
    /// # Errors
    ///
    /// * [PlatformErrorKind::InvalidArgument] when hwnd is zero or already has a bridge.
    /// * [PlatformErrorKind::NotFound] when hwnd is not a live window.
    /// * [PlatformErrorKind::Unsupported] when the window is not an OChart window (its window
    ///   procedure would not answer WM_GETOBJECT).
    pub fn attach(hwnd: isize) -> Result<Self, PlatformError> {
        if hwnd == 0 {
            return Err(PlatformError::invalid_argument(
                "window handle must be non-zero",
            ));
        }
        let handle = HWND(hwnd as *mut c_void);
        // SAFETY: IsWindow accepts any handle value and does not dereference it.
        if !unsafe { IsWindow(Some(handle)) }.as_bool() {
            return Err(PlatformError::new(
                PlatformErrorKind::NotFound,
                format!("window handle 0x{hwnd:x} is not a live window"),
            ));
        }
        let mut buffer = [0u16; 64];
        // SAFETY: handle is a live window and buffer is a valid writable slice.
        let length = unsafe { GetClassNameW(handle, &mut buffer) };
        let class_name = if length > 0 {
            String::from_utf16_lossy(&buffer[..length as usize])
        } else {
            String::new()
        };
        if class_name != CLASS_NAME_TEXT {
            return Err(PlatformError::unsupported(format!(
                "UiaBridge requires a window created by WindowsWindow (class {CLASS_NAME_TEXT:?}), got {class_name:?}"
            )));
        }
        let runtime = Arc::new(UiaRuntime::new(hwnd));
        register_bridge(hwnd, &runtime)?;
        Ok(Self { runtime, hwnd })
    }

    /// Window handle the bridge is attached to.
    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Replaces the projected tree after validating it.
    ///
    /// When UIA clients are listening, a changed focus raises
    /// UIA_AutomationFocusChangedEventId and a changed node layout (ids, parents or order)
    /// raises a ChildrenInvalidated structure-changed event on the root. Existing provider
    /// objects keep working and observe the new tree.
    ///
    /// # Errors
    ///
    /// Returns [PlatformErrorKind::InvalidArgument] when the tree fails validation.
    pub fn update_tree(&self, tree: UiaTree) -> Result<(), PlatformError> {
        tree.validate().map_err(|error| {
            PlatformError::invalid_argument(format!("invalid UI Automation tree: {error}"))
        })?;
        let previous = {
            let mut guard = self
                .runtime
                .tree
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            guard.replace(tree)
        };
        self.notify_changes(previous.as_ref());
        Ok(())
    }

    /// Alias for [update_tree](Self::update_tree).
    ///
    /// # Errors
    ///
    /// Returns [PlatformErrorKind::InvalidArgument] when the tree fails validation.
    pub fn set_tree(&self, tree: UiaTree) -> Result<(), PlatformError> {
        self.update_tree(tree)
    }

    /// Snapshot of the tree last passed to [update_tree](Self::update_tree).
    pub fn tree(&self) -> Option<UiaTree> {
        self.runtime.tree_snapshot()
    }

    /// Drains the requests queued by UIA pattern calls since the last poll, in arrival order.
    pub fn poll_actions(&self) -> Vec<UiaActionRequest> {
        self.runtime.drain_actions()
    }

    /// Detaches the bridge (equivalent to dropping it); UIA clients can no longer obtain the
    /// root provider afterwards.
    pub fn detach(self) {}

    fn notify_changes(&self, previous: Option<&UiaTree>) {
        if self.runtime.hwnd().is_none() {
            return;
        }
        let Some(current) = self.runtime.tree_snapshot() else {
            return;
        };
        // SAFETY: UiaClientsAreListening takes no pointers and reports whether any UIA client
        // is listening; events are skipped when nobody is listening.
        if !unsafe { UiaClientsAreListening() }.as_bool() {
            return;
        }
        // Events call back into UIA, which may re-enter our providers; never hold a lock here
        // and never let a panic cross back into the caller.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let previous_focus = previous.and_then(|tree| tree.focused);
            if let Some(focused) = current.focused
                && previous_focus != Some(focused)
            {
                raise_event_for_node(&self.runtime, focused, UIA_AutomationFocusChangedEventId);
            }
            let structure_changed = previous.is_none_or(|old| !same_structure(old, &current));
            if structure_changed && let Some(root) = current.root() {
                raise_structure_invalidated(&self.runtime, root.id);
            }
        }));
    }
}

impl Drop for UiaBridge {
    fn drop(&mut self) {
        unregister_bridge(self.hwnd, &self.runtime);
    }
}

impl std::fmt::Debug for UiaBridge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("UiaBridge")
            .field("hwnd", &self.hwnd)
            .finish_non_exhaustive()
    }
}

fn same_structure(left: &UiaTree, right: &UiaTree) -> bool {
    left.nodes.len() == right.nodes.len()
        && left
            .nodes
            .iter()
            .zip(&right.nodes)
            .all(|(a, b)| a.id == b.id && a.parent == b.parent)
}

fn raise_event_for_node(runtime: &Arc<UiaRuntime>, node_id: u64, event: UIA_EVENT_ID) {
    let raw = create_provider(runtime, node_id, SIMPLE_HEAD);
    // SAFETY: create_provider returned a fresh owned reference; the wrapper releases it after
    // the call returns.
    let provider = unsafe { IRawElementProviderSimple::from_raw(raw) };
    // SAFETY: provider is a live server-side provider; failures are non-fatal for the caller.
    let _ = unsafe { UiaRaiseAutomationEvent(&provider, event) };
}

fn raise_structure_invalidated(runtime: &Arc<UiaRuntime>, root_id: u64) {
    let raw = create_provider(runtime, root_id, SIMPLE_HEAD);
    // SAFETY: create_provider returned a fresh owned reference; the wrapper releases it after
    // the call returns.
    let provider = unsafe { IRawElementProviderSimple::from_raw(raw) };
    // SAFETY: a null runtime-id pointer with length 0 invalidates the whole root subtree.
    let _ = unsafe {
        UiaRaiseStructureChangedEvent(
            &provider,
            StructureChangeType_ChildrenInvalidated,
            ptr::null_mut(),
            0,
        )
    };
}

// ---------------------------------------------------------------------------------------------
// Hand-written COM provider objects
// ---------------------------------------------------------------------------------------------

/// One COM object exposing every interface the bridge can hand out. Each *_head field is an
/// interface pointer (its address is what COM sees); the canonical IUnknown pointer is the
/// address of simple_head.
#[repr(C)]
struct ProviderObject {
    simple_head: &'static IRawElementProviderSimple_Vtbl,
    fragment_head: &'static IRawElementProviderFragment_Vtbl,
    root_head: &'static IRawElementProviderFragmentRoot_Vtbl,
    invoke_head: &'static IInvokeProvider_Vtbl,
    value_head: &'static IValueProvider_Vtbl,
    select_head: &'static ISelectionItemProvider_Vtbl,
    toggle_head: &'static IToggleProvider_Vtbl,
    refs: AtomicU32,
    runtime: Arc<UiaRuntime>,
    node_id: u64,
}

const SIMPLE_HEAD: usize = std::mem::offset_of!(ProviderObject, simple_head);
const FRAGMENT_HEAD: usize = std::mem::offset_of!(ProviderObject, fragment_head);
const ROOT_HEAD: usize = std::mem::offset_of!(ProviderObject, root_head);
const INVOKE_HEAD: usize = std::mem::offset_of!(ProviderObject, invoke_head);
const VALUE_HEAD: usize = std::mem::offset_of!(ProviderObject, value_head);
const SELECT_HEAD: usize = std::mem::offset_of!(ProviderObject, select_head);
const TOGGLE_HEAD: usize = std::mem::offset_of!(ProviderObject, toggle_head);

impl ProviderObject {
    fn node<R>(&self, read: impl FnOnce(&UiaTree, &UiaNode) -> R) -> Option<R> {
        self.runtime.with_node(self.node_id, read)
    }

    fn supports(&self, predicate: impl FnOnce(&UiaNode) -> bool) -> bool {
        self.node(|_, node| predicate(node)).unwrap_or(false)
    }

    /// True while the attached window is still alive; removed windows report
    /// UIA_E_ELEMENTNOTAVAILABLE from every entry point.
    fn window_alive(&self) -> bool {
        self.runtime.hwnd().is_some()
    }
}

/// Allocates a provider object for node_id and returns the interface pointer for head (one of
/// the *_HEAD offsets) with a reference count of one. The returned pointer is always non-null.
fn create_provider(runtime: &Arc<UiaRuntime>, node_id: u64, head: usize) -> *mut c_void {
    let object = Box::new(ProviderObject {
        simple_head: &SIMPLE_VTABLE,
        fragment_head: &FRAGMENT_VTABLE,
        root_head: &ROOT_VTABLE,
        invoke_head: &INVOKE_VTABLE,
        value_head: &VALUE_VTABLE,
        select_head: &SELECT_VTABLE,
        toggle_head: &TOGGLE_VTABLE,
        refs: AtomicU32::new(1),
        runtime: Arc::clone(runtime),
        node_id,
    });
    let base = Box::into_raw(object).cast::<u8>();
    // SAFETY: head is one of the field offsets computed with offset_of! inside ProviderObject;
    // the added pointer stays inside the allocation until COM releases the final reference.
    unsafe { base.add(head).cast::<c_void>() }
}

/// Recovers the object base from an interface head pointer.
///
/// # Safety
///
/// this must point at the interface head field located at offset bytes inside a live
/// ProviderObject.
unsafe fn base_from(this: *mut c_void, offset: usize) -> *mut ProviderObject {
    // SAFETY: caller guarantees this is inside a ProviderObject at offset.
    unsafe { this.cast::<u8>().sub(offset).cast::<ProviderObject>() }
}

/// Borrows the provider for the duration of a COM call.
///
/// # Safety
///
/// this must be a valid interface head pointer of a live ProviderObject (COM guarantees the
/// object stays alive while a call is in progress because the caller holds a reference).
unsafe fn provider_from<'a>(this: *mut c_void, offset: usize) -> Option<&'a ProviderObject> {
    if this.is_null() {
        return None;
    }
    // SAFETY: see above.
    Some(unsafe { &*base_from(this, offset) })
}

/// Converts a UIA failure code (defined in the windows crate as u32) into an HRESULT.
const fn uia_hresult(code: u32) -> HRESULT {
    HRESULT(code as i32)
}

/// Runs a vtable body, converting any panic into E_FAIL so it never unwinds into UIA.
fn guard(body: impl FnOnce() -> HRESULT) -> HRESULT {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(E_FAIL)
}

unsafe fn add_ref_impl(this: *mut c_void, offset: usize) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: this points at the head field offset bytes into a live ProviderObject.
    let object = unsafe { &*base_from(this, offset) };
    let mut current = object.refs.load(Ordering::Relaxed);
    loop {
        if current == 0 || current == u32::MAX {
            return current;
        }
        match object.refs.compare_exchange_weak(
            current,
            current + 1,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return current + 1,
            Err(actual) => current = actual,
        }
    }
}

unsafe fn release_impl(this: *mut c_void, offset: usize) -> u32 {
    if this.is_null() {
        return 0;
    }
    // SAFETY: this points at the head field offset bytes into a live ProviderObject.
    let base = unsafe { base_from(this, offset) };
    // SAFETY: the object is alive because the caller holds a reference it is now releasing.
    let object = unsafe { &*base };
    let previous = object.refs.fetch_sub(1, Ordering::Release);
    if previous == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        // SAFETY: the last reference was just released; the Box is no longer reachable through
        // any interface pointer.
        drop(unsafe { Box::from_raw(base) });
        0
    } else if previous == 0 {
        // Defensive: an extra Release must not resurrect or free a live object.
        object.refs.store(0, Ordering::Relaxed);
        0
    } else {
        previous - 1
    }
}

unsafe fn query_interface_impl(
    this: *mut c_void,
    iid: *const GUID,
    ppv: *mut *mut c_void,
    offset: usize,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    // SAFETY: ppv is a valid out pointer checked above.
    unsafe { *ppv = ptr::null_mut() };
    if this.is_null() || iid.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: iid is a valid in pointer for the duration of the call.
    let requested = unsafe { *iid };
    // SAFETY: this points at the head field offset bytes into a live ProviderObject.
    let object = unsafe { &*base_from(this, offset) };
    let alive = object.window_alive();
    let target = if requested == <IUnknown as Interface>::IID
        || requested == <IRawElementProviderSimple as Interface>::IID
    {
        Some(SIMPLE_HEAD)
    } else if requested == <IRawElementProviderFragment as Interface>::IID {
        Some(FRAGMENT_HEAD)
    } else if requested == <IRawElementProviderFragmentRoot as Interface>::IID {
        (alive && object.runtime.is_root(object.node_id)).then_some(ROOT_HEAD)
    } else if requested == <IInvokeProvider as Interface>::IID {
        (alive && object.supports(UiaNode::supports_invoke)).then_some(INVOKE_HEAD)
    } else if requested == <IValueProvider as Interface>::IID {
        (alive && object.supports(UiaNode::supports_value)).then_some(VALUE_HEAD)
    } else if requested == <ISelectionItemProvider as Interface>::IID {
        (alive && object.supports(UiaNode::supports_selection_item)).then_some(SELECT_HEAD)
    } else if requested == <IToggleProvider as Interface>::IID {
        (alive && object.supports(UiaNode::supports_toggle)).then_some(TOGGLE_HEAD)
    } else {
        None
    };
    match target {
        Some(head) => {
            // SAFETY: forwarded COM call on a live interface pointer.
            unsafe { add_ref_impl(this, offset) };
            // SAFETY: head is a field offset inside the live object; the new interface pointer
            // owns the reference added above.
            let base = (object as *const ProviderObject).cast_mut().cast::<u8>();
            // SAFETY: head is within the allocation.
            let pointer = unsafe { base.add(head) }.cast::<c_void>();
            // SAFETY: ppv checked non-null.
            unsafe { *ppv = pointer };
            S_OK
        }
        None => E_NOINTERFACE,
    }
}

macro_rules! unknown_for_head {
    ($module:ident, $field:ident) => {
        mod $module {
            use super::{ProviderObject, add_ref_impl, query_interface_impl, release_impl};
            use std::ffi::c_void;
            use std::panic::{AssertUnwindSafe, catch_unwind};
            use windows::Win32::Foundation::E_FAIL;
            use windows::core::{GUID, HRESULT};

            const OFFSET: usize = std::mem::offset_of!(ProviderObject, $field);

            /// IUnknown::QueryInterface for this interface head. Panics are converted to E_FAIL.
            ///
            /// # Safety
            ///
            /// COM calling convention: this is a live interface pointer, iid/ppv follow COM rules.
            pub(super) unsafe extern "system" fn query_interface(
                this: *mut c_void,
                iid: *const GUID,
                ppv: *mut *mut c_void,
            ) -> HRESULT {
                // Never let a panic unwind into COM; convert it to E_FAIL.
                catch_unwind(AssertUnwindSafe(|| {
                    // SAFETY: forwarded COM call.
                    unsafe { query_interface_impl(this, iid, ppv, OFFSET) }
                }))
                .unwrap_or(E_FAIL)
            }

            /// IUnknown::AddRef for this interface head. Returns u32, cannot fail with an HRESULT
            /// and is panic-free by construction (null check and atomic increment only), so it is
            /// intentionally not wrapped in catch_unwind.
            ///
            /// # Safety
            ///
            /// COM calling convention: this is a live interface pointer.
            pub(super) unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
                // SAFETY: forwarded COM call.
                unsafe { add_ref_impl(this, OFFSET) }
            }

            /// IUnknown::Release for this interface head. Returns u32, cannot fail with an HRESULT
            /// and is panic-free by construction (null check, atomic decrement and Box drop with
            /// no panicking fields), so it is intentionally not wrapped in catch_unwind.
            ///
            /// # Safety
            ///
            /// COM calling convention: this is a live interface pointer.
            pub(super) unsafe extern "system" fn release(this: *mut c_void) -> u32 {
                // SAFETY: forwarded COM call.
                unsafe { release_impl(this, OFFSET) }
            }
        }
    };
}

unknown_for_head!(simple_unknown, simple_head);
unknown_for_head!(fragment_unknown, fragment_head);
unknown_for_head!(root_unknown, root_head);
unknown_for_head!(invoke_unknown, invoke_head);
unknown_for_head!(value_unknown, value_head);
unknown_for_head!(select_unknown, select_head);
unknown_for_head!(toggle_unknown, toggle_head);

// ---------------------------------------------------------------------------------------------
// VARIANT / property helpers
// ---------------------------------------------------------------------------------------------

fn make_variant(vt: VARENUM, value: VARIANT_0_0_0) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: value,
            }),
        },
    }
}

fn variant_i4(value: i32) -> VARIANT {
    make_variant(VT_I4, VARIANT_0_0_0 { lVal: value })
}

fn variant_bool(value: bool) -> VARIANT {
    make_variant(
        VT_BOOL,
        VARIANT_0_0_0 {
            boolVal: VARIANT_BOOL(if value { -1 } else { 0 }),
        },
    )
}

fn variant_bstr(value: &str) -> VARIANT {
    make_variant(
        VT_BSTR,
        VARIANT_0_0_0 {
            bstrVal: ManuallyDrop::new(BSTR::from(value)),
        },
    )
}

fn variant_rect(rect: WinUiaRect) -> VARIANT {
    // SAFETY: SafeArrayCreateVector allocates a one-dimensional VT_R8 array of four elements.
    let array = unsafe { SafeArrayCreateVector(VT_R8, 0, 4) };
    if array.is_null() {
        return VARIANT::default();
    }
    for (index, value) in [rect.left, rect.top, rect.width, rect.height]
        .into_iter()
        .enumerate()
    {
        let position = index as i32;
        // SAFETY: array is a live VT_R8 array of length four; position is in bounds and value
        // points to a valid f64 element for the duration of the call.
        let result = unsafe {
            SafeArrayPutElement(array.cast_const(), &position, (&raw const value).cast())
        };
        if result.is_err() {
            // SAFETY: array was created above and has not been handed out yet.
            let _ = unsafe { SafeArrayDestroy(array.cast_const()) };
            return VARIANT::default();
        }
    }
    make_variant(
        VARENUM(VT_ARRAY.0 | VT_R8.0),
        VARIANT_0_0_0 { parray: array },
    )
}

fn variant_not_supported() -> VARIANT {
    // SAFETY: UiaGetReservedNotSupportedValue takes no pointers and returns the standard
    // "not supported" COM object with a reference.
    match unsafe { UiaGetReservedNotSupportedValue() } {
        Ok(unknown) => make_variant(
            VT_UNKNOWN,
            VARIANT_0_0_0 {
                punkVal: ManuallyDrop::new(Some(unknown)),
            },
        ),
        Err(_) => VARIANT::default(),
    }
}

fn control_type_id(role: UiaRole) -> windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID {
    match role {
        UiaRole::Window | UiaRole::Dialog => UIA_WindowControlTypeId,
        UiaRole::Group => UIA_GroupControlTypeId,
        UiaRole::Button => UIA_ButtonControlTypeId,
        UiaRole::TextInput => UIA_EditControlTypeId,
        UiaRole::Tab => UIA_TabItemControlTypeId,
        UiaRole::TabList => UIA_TabControlTypeId,
        UiaRole::List => UIA_ListControlTypeId,
        UiaRole::ListItem => UIA_ListItemControlTypeId,
        UiaRole::CheckBox => UIA_CheckBoxControlTypeId,
        UiaRole::Slider => UIA_SliderControlTypeId,
        UiaRole::ComboBox => UIA_ComboBoxControlTypeId,
        UiaRole::Heading | UiaRole::Text => UIA_TextControlTypeId,
        UiaRole::RadioButton => UIA_RadioButtonControlTypeId,
        UiaRole::ToolBar => UIA_ToolBarControlTypeId,
        UiaRole::StatusBar => UIA_StatusBarControlTypeId,
        UiaRole::ProgressBar => UIA_ProgressBarControlTypeId,
        UiaRole::Splitter => UIA_ThumbControlTypeId,
        UiaRole::Menu => UIA_MenuControlTypeId,
        UiaRole::MenuItem => UIA_MenuItemControlTypeId,
        UiaRole::Pane => UIA_PaneControlTypeId,
        UiaRole::ToolTip => UIA_ToolTipControlTypeId,
    }
}

fn is_offscreen(runtime: &UiaRuntime, node: &UiaNode) -> bool {
    if node.bounds.is_empty() || !node.bounds.is_valid() {
        return true;
    }
    match runtime.hwnd() {
        // SAFETY: handle is live; IsWindowVisible takes no pointers.
        Some(handle) => !unsafe { IsWindowVisible(handle) }.as_bool(),
        None => true,
    }
}

fn screen_rect(runtime: &UiaRuntime, bounds: ochart_platform::uia::UiaRect) -> WinUiaRect {
    let width = f64::from(bounds.width.max(0.0));
    let height = f64::from(bounds.height.max(0.0));
    let mut left = f64::from(bounds.x);
    let mut top = f64::from(bounds.y);
    if let Some(handle) = runtime.hwnd() {
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: handle is live and origin is a valid in/out POINT.
        if unsafe { ClientToScreen(handle, &mut origin) }.as_bool() {
            left += f64::from(origin.x);
            top += f64::from(origin.y);
        }
    }
    WinUiaRect {
        left,
        top,
        width,
        height,
    }
}

fn runtime_id_array(node_id: u64) -> *mut SAFEARRAY {
    // Runtime ids start with UiaAppendRuntimeId followed by two 32-bit halves of the node id so
    // the full 64-bit id stays stable and unique.
    const LENGTH: u32 = 3;
    // SAFETY: SafeArrayCreateVector allocates a one-dimensional VT_I4 array with the given bounds.
    let array = unsafe { SafeArrayCreateVector(VT_I4, 0, LENGTH) };
    if array.is_null() {
        return ptr::null_mut();
    }
    let values = [
        UiaAppendRuntimeId as i32,
        (node_id >> 32) as u32 as i32,
        node_id as u32 as i32,
    ];
    for (index, value) in values.iter().enumerate() {
        let position = index as i32;
        // SAFETY: array is a live VT_I4 array of length three; position is in bounds and value
        // points to a valid i32 for the duration of the call.
        let result = unsafe {
            SafeArrayPutElement(array.cast_const(), &position, (&raw const *value).cast())
        };
        if result.is_err() {
            // SAFETY: array was created above and has not been handed out yet.
            let _ = unsafe { SafeArrayDestroy(array.cast_const()) };
            return ptr::null_mut();
        }
    }
    array
}

/// Copies a caller-supplied NUL-terminated wide string, capped at MAX_SET_VALUE_UNITS.
///
/// # Safety
///
/// `value` must be null or point to a NUL-terminated UTF-16 string that stays valid for reads
/// until its terminator or until `MAX_SET_VALUE_UNITS` code units have been read.
unsafe fn read_pcwstr(value: PCWSTR) -> String {
    let mut units = Vec::new();
    if !value.is_null() {
        for index in 0..MAX_SET_VALUE_UNITS {
            // SAFETY: the caller guarantees a NUL-terminated UTF-16 string valid for this many
            // code units; we stop at the first NUL or at the cap.
            let unit = unsafe { *value.as_ptr().add(index) };
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
    }
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------------------------
// IRawElementProviderSimple
// ---------------------------------------------------------------------------------------------

unsafe extern "system" fn simple_provider_options(
    this: *mut c_void,
    options: *mut ProviderOptions,
) -> HRESULT {
    guard(|| {
        if options.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(_object) = (unsafe { provider_from(this, SIMPLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        // SAFETY: options was checked non-null above.
        unsafe { options.write(ProviderOptions_ServerSideProvider) };
        S_OK
    })
}

unsafe extern "system" fn simple_get_pattern_provider(
    this: *mut c_void,
    pattern_id: UIA_PATTERN_ID,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SIMPLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let pattern_head = object.node(|_, node| {
            if pattern_id == UIA_InvokePatternId {
                node.supports_invoke().then_some(INVOKE_HEAD)
            } else if pattern_id == UIA_ValuePatternId {
                node.supports_value().then_some(VALUE_HEAD)
            } else if pattern_id == UIA_SelectionItemPatternId {
                node.supports_selection_item().then_some(SELECT_HEAD)
            } else if pattern_id == UIA_TogglePatternId {
                node.supports_toggle().then_some(TOGGLE_HEAD)
            } else {
                None
            }
        });
        let Some(pattern_head) = pattern_head else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        if let Some(head) = pattern_head {
            let raw = create_provider(&object.runtime, object.node_id, head);
            // SAFETY: out was checked non-null above.
            unsafe { *out = raw };
        }
        S_OK
    })
}

unsafe extern "system" fn simple_get_property_value(
    this: *mut c_void,
    property_id: UIA_PROPERTY_ID,
    out: *mut VARIANT,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SIMPLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(node) = object.node(|_, node| node.clone()) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let value = if property_id == UIA_ControlTypePropertyId {
            variant_i4(control_type_id(node.role).0)
        } else if property_id == UIA_NamePropertyId {
            variant_bstr(&node.name)
        } else if property_id == UIA_HelpTextPropertyId
            || property_id == UIA_FullDescriptionPropertyId
        {
            match &node.description {
                Some(text) => variant_bstr(text),
                None => variant_not_supported(),
            }
        } else if property_id == UIA_IsEnabledPropertyId {
            variant_bool(node.enabled)
        } else if property_id == UIA_IsKeyboardFocusablePropertyId {
            variant_bool(node.focusable)
        } else if property_id == UIA_HasKeyboardFocusPropertyId {
            variant_bool(node.focused)
        } else if property_id == UIA_IsOffscreenPropertyId {
            variant_bool(is_offscreen(&object.runtime, &node))
        } else if property_id == UIA_BoundingRectanglePropertyId {
            if is_offscreen(&object.runtime, &node) {
                variant_rect(WinUiaRect {
                    left: 0.0,
                    top: 0.0,
                    width: 0.0,
                    height: 0.0,
                })
            } else {
                variant_rect(screen_rect(&object.runtime, node.bounds))
            }
        } else if property_id == UIA_IsControlElementPropertyId
            || property_id == UIA_IsContentElementPropertyId
        {
            variant_bool(true)
        } else if property_id == UIA_ValueValuePropertyId {
            match &node.value {
                Some(text) => variant_bstr(text),
                None => variant_not_supported(),
            }
        } else if property_id == UIA_ValueIsReadOnlyPropertyId {
            variant_bool(node.value_is_read_only())
        } else if property_id == UIA_IsInvokePatternAvailablePropertyId {
            variant_bool(node.supports_invoke())
        } else if property_id == UIA_IsValuePatternAvailablePropertyId {
            variant_bool(node.supports_value())
        } else if property_id == UIA_IsTogglePatternAvailablePropertyId {
            variant_bool(node.supports_toggle())
        } else if property_id == UIA_IsSelectionItemPatternAvailablePropertyId {
            variant_bool(node.supports_selection_item())
        } else if property_id == UIA_ToggleToggleStatePropertyId {
            variant_i4(match node.checked {
                Some(true) => ToggleState_On.0,
                Some(false) => ToggleState_Off.0,
                None => ToggleState_Indeterminate.0,
            })
        } else if property_id == UIA_SelectionItemIsSelectedPropertyId {
            variant_bool(node.selected.unwrap_or(false))
        } else if property_id == UIA_IsDialogPropertyId {
            variant_bool(node.role == UiaRole::Dialog)
        } else {
            variant_not_supported()
        };
        // SAFETY: out was checked non-null above and now holds an owned VARIANT.
        unsafe { out.write(value) };
        S_OK
    })
}

unsafe extern "system" fn simple_host_raw_element_provider(
    this: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SIMPLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        if !object.runtime.is_root(object.node_id) {
            return S_OK;
        }
        let Some(handle) = object.runtime.hwnd() else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        // SAFETY: handle is a live window; the returned host provider owns one reference.
        if let Ok(provider) = unsafe { UiaHostProviderFromHwnd(handle) } {
            // SAFETY: out was checked non-null; ownership of the reference moves to the caller.
            unsafe { *out = provider.into_raw() };
        }
        S_OK
    })
}

// ---------------------------------------------------------------------------------------------
// IRawElementProviderFragment
// ---------------------------------------------------------------------------------------------

unsafe extern "system" fn fragment_navigate(
    this: *mut c_void,
    direction: NavigateDirection,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let known = direction == NavigateDirection_Parent
            || direction == NavigateDirection_NextSibling
            || direction == NavigateDirection_PreviousSibling
            || direction == NavigateDirection_FirstChild
            || direction == NavigateDirection_LastChild;
        if !known {
            return E_INVALIDARG;
        }
        let target = object.node(|tree, node| {
            if direction == NavigateDirection_Parent {
                node.parent
            } else if direction == NavigateDirection_NextSibling {
                tree.next_sibling(node.id).map(|sibling| sibling.id)
            } else if direction == NavigateDirection_PreviousSibling {
                tree.previous_sibling(node.id).map(|sibling| sibling.id)
            } else if direction == NavigateDirection_FirstChild {
                tree.first_child(node.id).map(|child| child.id)
            } else {
                tree.last_child(node.id).map(|child| child.id)
            }
        });
        let Some(target) = target else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let Some(target_id) = target else {
            // No relative element in that direction: S_OK with a null out pointer.
            return S_OK;
        };
        let raw = create_provider(&object.runtime, target_id, FRAGMENT_HEAD);
        // SAFETY: out was checked non-null above.
        unsafe { *out = raw };
        S_OK
    })
}

unsafe extern "system" fn fragment_get_runtime_id(
    this: *mut c_void,
    out: *mut *mut SAFEARRAY,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let array = runtime_id_array(object.node_id);
        if array.is_null() {
            return E_OUTOFMEMORY;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = array };
        S_OK
    })
}

unsafe extern "system" fn fragment_bounding_rectangle(
    this: *mut c_void,
    out: *mut WinUiaRect,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(node) = object.node(|_, node| node.clone()) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let rect = if is_offscreen(&object.runtime, &node) {
            WinUiaRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            }
        } else {
            screen_rect(&object.runtime, node.bounds)
        };
        // SAFETY: out was checked non-null above.
        unsafe { out.write(rect) };
        S_OK
    })
}

unsafe extern "system" fn fragment_get_embedded_fragment_roots(
    this: *mut c_void,
    out: *mut *mut SAFEARRAY,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        S_OK
    })
}

unsafe extern "system" fn fragment_set_focus(this: *mut c_void) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(node) = object.node(|_, node| node.clone()) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        if !node.enabled {
            return uia_hresult(UIA_E_ELEMENTNOTENABLED);
        }
        if !node.focusable {
            return uia_hresult(UIA_E_NOTSUPPORTED);
        }
        object.runtime.push_action(UiaActionRequest::focus(node.id));
        S_OK
    })
}

unsafe extern "system" fn fragment_fragment_root(
    this: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, FRAGMENT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() || object.node(|_, _| ()).is_none() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(root_id) = object.runtime.root_id() else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let raw = create_provider(&object.runtime, root_id, ROOT_HEAD);
        // SAFETY: out was checked non-null above.
        unsafe { *out = raw };
        S_OK
    })
}

// ---------------------------------------------------------------------------------------------
// IRawElementProviderFragmentRoot
// ---------------------------------------------------------------------------------------------

unsafe extern "system" fn root_element_provider_from_point(
    this: *mut c_void,
    x: f64,
    y: f64,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, ROOT_HEAD) }) else {
            return E_INVALIDARG;
        };
        let Some(handle) = object.runtime.hwnd() else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let Some(tree) = object.runtime.tree_snapshot() else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let Some(root_id) = tree.root().map(|node| node.id) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        // Validate before any float-to-int cast: non-finite coordinates and values outside the
        // i32 range fall back to the root provider without calling ScreenToClient.
        let in_range = x.is_finite()
            && y.is_finite()
            && x >= f64::from(i32::MIN)
            && x <= f64::from(i32::MAX)
            && y >= f64::from(i32::MIN)
            && y <= f64::from(i32::MAX);
        let target_id = if in_range {
            let mut point = POINT {
                x: x as i32,
                y: y as i32,
            };
            // SAFETY: handle is live and point is a valid in/out POINT.
            let converted = unsafe { ScreenToClient(handle, &mut point) }.as_bool();
            if converted {
                tree.hit_test(point.x as f32, point.y as f32)
                    .unwrap_or(root_id)
            } else {
                root_id
            }
        } else {
            root_id
        };
        let raw = create_provider(&object.runtime, target_id, FRAGMENT_HEAD);
        // SAFETY: out was checked non-null above.
        unsafe { *out = raw };
        S_OK
    })
}

unsafe extern "system" fn root_get_focus(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, ROOT_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(focused) = object.runtime.with_tree(|tree| tree.focused) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        let Some(focused) = focused else {
            return S_OK;
        };
        let raw = create_provider(&object.runtime, focused, FRAGMENT_HEAD);
        // SAFETY: out was checked non-null above.
        unsafe { *out = raw };
        S_OK
    })
}

// ---------------------------------------------------------------------------------------------
// Pattern providers
// ---------------------------------------------------------------------------------------------

unsafe extern "system" fn invoke_invoke(this: *mut c_void) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, INVOKE_HEAD) }) else {
            return E_INVALIDARG;
        };
        if !object.window_alive() {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        }
        let Some(node) = object.node(|_, node| node.clone()) else {
            return uia_hresult(UIA_E_ELEMENTNOTAVAILABLE);
        };
        if !node.supports_invoke() {
            return uia_hresult(UIA_E_NOTSUPPORTED);
        }
        if !node.enabled {
            return uia_hresult(UIA_E_ELEMENTNOTENABLED);
        }
        object
            .runtime
            .push_action(UiaActionRequest::new(node.id, UiaAction::Invoke));
        S_OK
    })
}

/// Returns the node backing a pattern interface if it exists and still supports the pattern.
fn pattern_node(
    object: &ProviderObject,
    supported: impl FnOnce(&UiaNode) -> bool,
) -> Result<UiaNode, HRESULT> {
    if !object.window_alive() {
        return Err(uia_hresult(UIA_E_ELEMENTNOTAVAILABLE));
    }
    let Some(node) = object.node(|_, node| node.clone()) else {
        return Err(uia_hresult(UIA_E_ELEMENTNOTAVAILABLE));
    };
    if !supported(&node) {
        return Err(uia_hresult(UIA_E_NOTSUPPORTED));
    }
    Ok(node)
}

unsafe extern "system" fn value_set_value(this: *mut c_void, value: PCWSTR) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, VALUE_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_value) {
            Ok(node) => node,
            Err(error) => return error,
        };
        if !node.enabled {
            return uia_hresult(UIA_E_ELEMENTNOTENABLED);
        }
        if node.value_is_read_only() {
            return uia_hresult(UIA_E_INVALIDOPERATION);
        }
        if value.is_null() {
            return E_INVALIDARG;
        }
        // SAFETY: value was checked non-null above and the COM caller guarantees a
        // NUL-terminated UTF-16 string valid for the duration of this SetValue call.
        let text = unsafe { read_pcwstr(value) };
        object
            .runtime
            .push_action(UiaActionRequest::set_value(node.id, text));
        S_OK
    })
}

unsafe extern "system" fn value_value(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, VALUE_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_value) {
            Ok(node) => node,
            Err(error) => return error,
        };
        let bstr = BSTR::from(node.value_text());
        // SAFETY: out was checked non-null; the caller owns the returned BSTR.
        unsafe { *out = bstr.into_raw().cast_mut().cast::<c_void>() };
        S_OK
    })
}

unsafe extern "system" fn value_is_read_only(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, VALUE_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_value) {
            Ok(node) => node,
            Err(error) => return error,
        };
        // SAFETY: out was checked non-null above.
        unsafe { out.write(BOOL(i32::from(node.value_is_read_only()))) };
        S_OK
    })
}

unsafe extern "system" fn select_select(this: *mut c_void) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SELECT_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_selection_item) {
            Ok(node) => node,
            Err(error) => return error,
        };
        if !node.enabled {
            return uia_hresult(UIA_E_ELEMENTNOTENABLED);
        }
        object
            .runtime
            .push_action(UiaActionRequest::new(node.id, UiaAction::Select));
        S_OK
    })
}

/// Single-selection containers reject AddToSelection and RemoveFromSelection.
unsafe extern "system" fn select_unsupported(this: *mut c_void) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SELECT_HEAD) }) else {
            return E_INVALIDARG;
        };
        match pattern_node(object, UiaNode::supports_selection_item) {
            Ok(_) => uia_hresult(UIA_E_INVALIDOPERATION),
            Err(error) => error,
        }
    })
}

unsafe extern "system" fn select_is_selected(this: *mut c_void, out: *mut BOOL) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SELECT_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_selection_item) {
            Ok(node) => node,
            Err(error) => return error,
        };
        // SAFETY: out was checked non-null above.
        unsafe { out.write(BOOL(i32::from(node.selected.unwrap_or(false)))) };
        S_OK
    })
}

unsafe extern "system" fn select_selection_container(
    this: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: out was checked non-null above.
        unsafe { *out = ptr::null_mut() };
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, SELECT_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_selection_item) {
            Ok(node) => node,
            Err(error) => return error,
        };
        let Some(parent_id) = node.parent else {
            return S_OK;
        };
        let raw = create_provider(&object.runtime, parent_id, SIMPLE_HEAD);
        // SAFETY: out was checked non-null above.
        unsafe { *out = raw };
        S_OK
    })
}

unsafe extern "system" fn toggle_toggle(this: *mut c_void) -> HRESULT {
    guard(|| {
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, TOGGLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_toggle) {
            Ok(node) => node,
            Err(error) => return error,
        };
        if !node.enabled {
            return uia_hresult(UIA_E_ELEMENTNOTENABLED);
        }
        object
            .runtime
            .push_action(UiaActionRequest::new(node.id, UiaAction::Toggle));
        S_OK
    })
}

unsafe extern "system" fn toggle_state(this: *mut c_void, out: *mut ToggleState) -> HRESULT {
    guard(|| {
        if out.is_null() {
            return E_POINTER;
        }
        // SAFETY: this is a live interface pointer supplied by COM.
        let Some(object) = (unsafe { provider_from(this, TOGGLE_HEAD) }) else {
            return E_INVALIDARG;
        };
        let node = match pattern_node(object, UiaNode::supports_toggle) {
            Ok(node) => node,
            Err(error) => return error,
        };
        let state = match node.checked {
            Some(true) => ToggleState_On,
            Some(false) => ToggleState_Off,
            None => ToggleState_Indeterminate,
        };
        // SAFETY: out was checked non-null above.
        unsafe { out.write(state) };
        S_OK
    })
}

// ---------------------------------------------------------------------------------------------
// Static vtables
// ---------------------------------------------------------------------------------------------

static SIMPLE_VTABLE: IRawElementProviderSimple_Vtbl = IRawElementProviderSimple_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: simple_unknown::query_interface,
        AddRef: simple_unknown::add_ref,
        Release: simple_unknown::release,
    },
    ProviderOptions: simple_provider_options,
    GetPatternProvider: simple_get_pattern_provider,
    GetPropertyValue: simple_get_property_value,
    HostRawElementProvider: simple_host_raw_element_provider,
};

static FRAGMENT_VTABLE: IRawElementProviderFragment_Vtbl = IRawElementProviderFragment_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: fragment_unknown::query_interface,
        AddRef: fragment_unknown::add_ref,
        Release: fragment_unknown::release,
    },
    Navigate: fragment_navigate,
    GetRuntimeId: fragment_get_runtime_id,
    BoundingRectangle: fragment_bounding_rectangle,
    GetEmbeddedFragmentRoots: fragment_get_embedded_fragment_roots,
    SetFocus: fragment_set_focus,
    FragmentRoot: fragment_fragment_root,
};

static ROOT_VTABLE: IRawElementProviderFragmentRoot_Vtbl = IRawElementProviderFragmentRoot_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: root_unknown::query_interface,
        AddRef: root_unknown::add_ref,
        Release: root_unknown::release,
    },
    ElementProviderFromPoint: root_element_provider_from_point,
    GetFocus: root_get_focus,
};

static INVOKE_VTABLE: IInvokeProvider_Vtbl = IInvokeProvider_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: invoke_unknown::query_interface,
        AddRef: invoke_unknown::add_ref,
        Release: invoke_unknown::release,
    },
    Invoke: invoke_invoke,
};

static VALUE_VTABLE: IValueProvider_Vtbl = IValueProvider_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: value_unknown::query_interface,
        AddRef: value_unknown::add_ref,
        Release: value_unknown::release,
    },
    SetValue: value_set_value,
    Value: value_value,
    IsReadOnly: value_is_read_only,
};

static SELECT_VTABLE: ISelectionItemProvider_Vtbl = ISelectionItemProvider_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: select_unknown::query_interface,
        AddRef: select_unknown::add_ref,
        Release: select_unknown::release,
    },
    Select: select_select,
    AddToSelection: select_unsupported,
    RemoveFromSelection: select_unsupported,
    IsSelected: select_is_selected,
    SelectionContainer: select_selection_container,
};

static TOGGLE_VTABLE: IToggleProvider_Vtbl = IToggleProvider_Vtbl {
    base__: windows::core::IUnknown_Vtbl {
        QueryInterface: toggle_unknown::query_interface,
        AddRef: toggle_unknown::add_ref,
        Release: toggle_unknown::release,
    },
    Toggle: toggle_toggle,
    ToggleState: toggle_state,
};

#[cfg(test)]
mod tests {
    use super::*;
    use ochart_platform::WindowOptions;
    use ochart_platform::uia::UiaRect;
    use windows::Win32::System::Ole::{
        SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
    };
    use windows::Win32::System::Variant::VariantClear;

    use crate::WindowsWindow;

    const ROOT: u64 = 1;
    const SAVE: u64 = 2;
    const SYMBOL: u64 = 3;
    const LOCKED: u64 = 4;
    const DISABLED: u64 = 5;
    const GRID: u64 = 6;
    const TABS: u64 = 7;
    const TAB_A: u64 = 8;
    const TAB_B: u64 = 9;
    const LIST: u64 = 10;
    const ROW_A: u64 = 11;
    const ROW_B: u64 = 12;
    const COMBO: u64 = 13;
    const LABEL: u64 = 14;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> UiaRect {
        UiaRect::new(x, y, width, height)
    }

    fn sample_tree() -> UiaTree {
        let nodes = vec![
            UiaNode::new(
                ROOT,
                None,
                UiaRole::Window,
                "OChart Test",
                rect(0.0, 0.0, 640.0, 480.0),
            ),
            UiaNode::new(
                SAVE,
                Some(ROOT),
                UiaRole::Button,
                "Save",
                rect(10.0, 10.0, 80.0, 28.0),
            )
            .with_description("Ctrl+S")
            .with_action(UiaAction::Invoke)
            .with_focusable(true)
            .with_focused(true),
            UiaNode::new(
                SYMBOL,
                Some(ROOT),
                UiaRole::TextInput,
                "Symbol",
                rect(100.0, 10.0, 160.0, 28.0),
            )
            .with_value("BTCUSD")
            .with_description("Trading symbol")
            .with_action(UiaAction::SetValue)
            .with_focusable(true),
            UiaNode::new(
                LOCKED,
                Some(ROOT),
                UiaRole::TextInput,
                "Read only",
                rect(270.0, 10.0, 100.0, 28.0),
            )
            .with_value("fixed"),
            UiaNode::new(
                DISABLED,
                Some(ROOT),
                UiaRole::Button,
                "Disabled",
                rect(10.0, 50.0, 80.0, 28.0),
            )
            .with_action(UiaAction::Invoke)
            .with_enabled(false),
            UiaNode::new(
                GRID,
                Some(ROOT),
                UiaRole::CheckBox,
                "Show grid",
                rect(100.0, 50.0, 100.0, 24.0),
            )
            .with_action(UiaAction::Toggle)
            .with_checked(true)
            .with_focusable(true),
            UiaNode::new(
                TABS,
                Some(ROOT),
                UiaRole::Group,
                "Tabs",
                rect(10.0, 90.0, 260.0, 40.0),
            ),
            UiaNode::new(
                TAB_A,
                Some(TABS),
                UiaRole::Tab,
                "General",
                rect(10.0, 90.0, 80.0, 32.0),
            )
            .with_action(UiaAction::Select)
            .with_selected(true),
            UiaNode::new(
                TAB_B,
                Some(TABS),
                UiaRole::Tab,
                "Appearance",
                rect(92.0, 90.0, 100.0, 32.0),
            )
            .with_action(UiaAction::Select)
            .with_selected(false),
            UiaNode::new(
                LIST,
                Some(ROOT),
                UiaRole::List,
                "Watchlist",
                rect(10.0, 140.0, 300.0, 60.0),
            ),
            UiaNode::new(
                ROW_A,
                Some(LIST),
                UiaRole::ListItem,
                "BTCUSDT",
                rect(10.0, 140.0, 300.0, 24.0),
            )
            .with_value("64118.0")
            .with_action(UiaAction::Select)
            .with_selected(true),
            UiaNode::new(
                ROW_B,
                Some(LIST),
                UiaRole::ListItem,
                "ETHUSDT",
                rect(10.0, 164.0, 300.0, 24.0),
            )
            .with_value("3120.5")
            .with_action(UiaAction::Select)
            .with_selected(false),
            UiaNode::new(
                COMBO,
                Some(ROOT),
                UiaRole::ComboBox,
                "Timeframe",
                rect(330.0, 10.0, 120.0, 28.0),
            )
            .with_value("1m")
            .with_action(UiaAction::SetValue)
            .with_focusable(true),
            UiaNode::new(
                LABEL,
                Some(ROOT),
                UiaRole::Text,
                "Status",
                rect(10.0, 220.0, 200.0, 24.0),
            )
            .with_value("Ready"),
        ];
        UiaTree::with_focused(nodes, Some(SAVE)).expect("sample tree is valid")
    }

    struct Fixture {
        bridge: UiaBridge,
        window: WindowsWindow,
        _window_guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Fixture {
        fn new(title: &str, mut tree: UiaTree) -> Self {
            let window_guard = crate::tests::window_test_lock();
            let options = WindowOptions::popup(title, 640, 480);
            let window = WindowsWindow::create(&options).expect("test window is created");
            let bridge = UiaBridge::attach(window.raw_handle()).expect("bridge attaches");
            if let Some(root) = tree.nodes.iter_mut().find(|node| node.id == ROOT) {
                root.name = title.to_owned();
            }
            bridge.update_tree(tree).expect("tree updates");
            Self {
                bridge,
                window,
                _window_guard: window_guard,
            }
        }

        fn hwnd(&self) -> HWND {
            HWND(self.window.raw_handle() as *mut c_void)
        }

        fn runtime(&self) -> &Arc<UiaRuntime> {
            &self.bridge.runtime
        }

        fn set(&self, tree: UiaTree) {
            self.bridge.update_tree(tree).expect("tree updates");
        }
    }

    fn provider(fixture: &Fixture, node_id: u64) -> *mut c_void {
        create_provider(fixture.runtime(), node_id, SIMPLE_HEAD)
    }

    /// First three vtable entries shared by every COM interface.
    #[repr(C)]
    struct RawUnknownVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    /// Returns the static vtable behind a live COM interface pointer handed out by the test's
    /// providers. Only the first word (the vtable pointer) is read; the vtable itself is one of
    /// the static vtables in the parent module, so the returned reference is 'static.
    ///
    /// # Safety
    ///
    /// `pointer` must be a live COM interface pointer of interface type `T` whose first word
    /// points at a static vtable of type `T`, and the reference that keeps the interface alive must
    /// be held by the caller for as long as the returned reference is used.
    unsafe fn vtbl_of<T>(pointer: *mut c_void) -> &'static T {
        // SAFETY: the caller guarantees pointer is a live interface pointer whose first word
        // points at the matching static vtable of type T.
        unsafe { &**(pointer as *const *const T) }
    }

    fn add_ref(pointer: *mut c_void) -> u32 {
        // SAFETY: pointer is a live COM interface pointer held by this test; its first word points at a vtable whose first three entries are the IUnknown methods described by RawUnknownVtbl.
        let vtbl = unsafe { vtbl_of::<RawUnknownVtbl>(pointer) };
        // SAFETY: pointer is a live COM interface pointer.
        unsafe { (vtbl.add_ref)(pointer) }
    }

    fn release(pointer: *mut c_void) -> u32 {
        assert!(!pointer.is_null(), "release of null interface");
        // SAFETY: pointer is a live COM interface pointer held by this test; its first word points at a vtable whose first three entries are the IUnknown methods described by RawUnknownVtbl.
        let vtbl = unsafe { vtbl_of::<RawUnknownVtbl>(pointer) };
        // SAFETY: pointer is a live COM interface pointer whose reference is being released.
        unsafe { (vtbl.release)(pointer) }
    }

    fn query(pointer: *mut c_void, iid: GUID) -> Result<*mut c_void, HRESULT> {
        // SAFETY: pointer is a live COM interface pointer held by this test; its first word points at a vtable whose first three entries are the IUnknown methods described by RawUnknownVtbl.
        let vtbl = unsafe { vtbl_of::<RawUnknownVtbl>(pointer) };
        let mut out: *mut c_void = ptr::null_mut();
        // SAFETY: pointer is a live COM interface pointer; iid and out are valid for the call.
        let hr = unsafe { (vtbl.query_interface)(pointer, &iid, &mut out) };
        if hr == S_OK {
            assert!(!out.is_null());
            Ok(out)
        } else {
            assert!(
                out.is_null(),
                "failed QueryInterface must null the out pointer"
            );
            Err(hr)
        }
    }

    fn get_property(provider: *mut c_void, property: UIA_PROPERTY_ID) -> VARIANT {
        // SAFETY: provider is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let vtbl = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(provider) };
        let mut variant = VARIANT::default();
        // SAFETY: provider is live; variant is a valid out pointer.
        let hr = unsafe { (vtbl.GetPropertyValue)(provider, property, &mut variant) };
        assert_eq!(hr, S_OK, "GetPropertyValue({})", property.0);
        variant
    }

    fn get_pattern(provider: *mut c_void, pattern: UIA_PATTERN_ID) -> *mut c_void {
        // SAFETY: provider is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let vtbl = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(provider) };
        let mut out: *mut c_void = ptr::null_mut();
        // SAFETY: provider is live; out is a valid out pointer.
        let hr = unsafe { (vtbl.GetPatternProvider)(provider, pattern, &mut out) };
        assert_eq!(hr, S_OK, "GetPatternProvider({})", pattern.0);
        out
    }

    fn variant_inner(variant: &VARIANT) -> &VARIANT_0_0 {
        // SAFETY: every VARIANT handled in these tests was produced by our own helpers and is
        // initialised with the Anonymous/VARIANT_0_0 representation.
        unsafe { &variant.Anonymous.Anonymous }
    }

    fn clear(variant: &mut VARIANT) {
        // SAFETY: variant is an owned VARIANT produced by our provider.
        let _ = unsafe { VariantClear(variant) };
    }

    fn take_i4(mut variant: VARIANT) -> i32 {
        // SAFETY: the VARIANT was produced by our provider with vt == VT_I4, so lVal is the live union field.
        let value = unsafe { variant_inner(&variant).Anonymous.lVal };
        clear(&mut variant);
        value
    }

    fn take_bool(mut variant: VARIANT) -> bool {
        let inner = variant_inner(&variant);
        assert!(inner.vt == VT_BOOL, "expected VT_BOOL, got {}", inner.vt.0);
        // SAFETY: take_bool asserted vt == VT_BOOL above, so boolVal is the live union field.
        let raw = unsafe { inner.Anonymous.boolVal.0 };
        clear(&mut variant);
        raw != 0
    }

    fn take_bstr(mut variant: VARIANT) -> String {
        let text = {
            let inner = variant_inner(&variant);
            assert!(inner.vt == VT_BSTR, "expected VT_BSTR, got {}", inner.vt.0);
            // SAFETY: vt is VT_BSTR, so bstrVal is a live BSTR owned by the variant.
            unsafe { inner.Anonymous.bstrVal.display().to_string() }
        };
        clear(&mut variant);
        text
    }

    fn take_rect(mut variant: VARIANT) -> [f64; 4] {
        let inner = variant_inner(&variant);
        assert_eq!(inner.vt, VARENUM(VT_ARRAY.0 | VT_R8.0));
        // SAFETY: take_rect asserted vt == VT_ARRAY | VT_R8 above, so parray is the live union field.
        let array = unsafe { inner.Anonymous.parray };
        assert!(!array.is_null());
        // SAFETY: array is a live one-dimensional VT_R8 SAFEARRAY.
        let lower = unsafe { SafeArrayGetLBound(array.cast_const(), 1) }.expect("lbound");
        // SAFETY: array is the same live one-dimensional VT_R8 SAFEARRAY checked above.
        let upper = unsafe { SafeArrayGetUBound(array.cast_const(), 1) }.expect("ubound");
        assert_eq!((lower, upper), (0, 3));
        let mut values = [0.0f64; 4];
        for (index, slot) in values.iter_mut().enumerate() {
            let position = index as i32;
            // SAFETY: array is live; position is in bounds; slot is a valid f64 out pointer.
            let result = unsafe {
                SafeArrayGetElement(array.cast_const(), &position, (slot as *mut f64).cast())
            };
            assert!(result.is_ok());
        }
        clear(&mut variant);
        values
    }

    fn is_not_supported(mut variant: VARIANT) -> bool {
        let vt = variant_inner(&variant).vt;
        clear(&mut variant);
        vt == VT_UNKNOWN
    }

    /// Reads Name through IRawElementProviderSimple, whatever interface head the pointer is.
    fn read_name(pointer: *mut c_void) -> String {
        let simple = query(pointer, <IRawElementProviderSimple as Interface>::IID)
            .expect("interface exposes IRawElementProviderSimple");
        let name = take_bstr(get_property(simple, UIA_NamePropertyId));
        let _ = release(simple);
        name
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // ---------------------------------------------------------------------------------------

    #[test]
    fn bridge_attach_validates_handle_and_window() {
        let _window_guard = crate::tests::window_test_lock();
        let zero = UiaBridge::attach(0).expect_err("zero handle is rejected");
        assert_eq!(zero.kind(), PlatformErrorKind::InvalidArgument);

        let bogus = UiaBridge::attach(0x7fff_fff0).expect_err("bogus handle is rejected");
        assert_eq!(bogus.kind(), PlatformErrorKind::NotFound);

        let window = WindowsWindow::create(&WindowOptions::popup("UIA attach test", 320, 200))
            .expect("window is created");
        let handle = window.raw_handle();
        let first = UiaBridge::attach(handle).expect("first bridge attaches");
        assert_eq!(first.hwnd(), handle);
        let second = UiaBridge::attach(handle).expect_err("second bridge is rejected");
        assert_eq!(second.kind(), PlatformErrorKind::InvalidArgument);
        first.detach();
        let third = UiaBridge::attach(handle).expect("bridge can reattach after detach");
        drop(third);
        let fourth = UiaBridge::attach(handle).expect("bridge can reattach after drop");
        drop(fourth);

        // Dropping the window without dropping the bridge first must not leave a stale
        // registration that a reused handle could resolve to.
        let fifth = UiaBridge::attach(handle).expect("bridge attaches again");
        drop(window);
        assert!(
            handle_wm_getobject(
                HWND(handle as *mut c_void),
                WPARAM(0),
                LPARAM(UiaRootObjectId as isize)
            )
            .is_none()
        );
        drop(fifth);
    }

    #[test]
    fn bridge_validates_and_replaces_tree() {
        let fixture = Fixture::new("UIA tree test", sample_tree());
        assert_eq!(fixture.bridge.tree().map(|tree| tree.nodes.len()), Some(14));
        assert!(fixture.bridge.poll_actions().is_empty());

        let empty = UiaTree {
            nodes: Vec::new(),
            focused: None,
        };
        let error = fixture
            .bridge
            .update_tree(empty)
            .expect_err("empty tree is rejected");
        assert_eq!(error.kind(), PlatformErrorKind::InvalidArgument);
        assert!(error.message().contains("no nodes"));
        // The rejected update left the previous tree in place.
        assert_eq!(fixture.bridge.tree().map(|tree| tree.nodes.len()), Some(14));

        let mut renamed = sample_tree();
        renamed.nodes[1].name = "Save all".to_owned();
        fixture
            .bridge
            .set_tree(renamed)
            .expect("set_tree alias updates");
        let tree = fixture.bridge.tree().expect("tree present");
        assert_eq!(
            tree.node(SAVE).map(|node| node.name.as_str()),
            Some("Save all")
        );
    }

    #[test]
    fn provider_properties_match_tree_nodes() {
        let fixture = Fixture::new("UIA properties test", sample_tree());

        // Root window: control type, name, provider options, host provider, bounding rect.
        let root = provider(&fixture, ROOT);
        assert_eq!(
            take_i4(get_property(root, UIA_ControlTypePropertyId)),
            UIA_WindowControlTypeId.0
        );
        assert_eq!(read_name(root), "UIA properties test");
        assert!(is_not_supported(get_property(root, UIA_HelpTextPropertyId)));
        assert!(take_bool(get_property(root, UIA_IsEnabledPropertyId)));
        assert!(!take_bool(get_property(
            root,
            UIA_HasKeyboardFocusPropertyId
        )));
        assert!(!take_bool(get_property(root, UIA_IsOffscreenPropertyId)));
        let bounds = take_rect(get_property(root, UIA_BoundingRectanglePropertyId));
        assert_eq!(bounds[2], 640.0);
        assert_eq!(bounds[3], 480.0);
        let mut screen_origin = POINT { x: 0, y: 0 };
        // SAFETY: fixture window is live and screen_origin is a valid POINT.
        assert!(unsafe { ClientToScreen(fixture.hwnd(), &mut screen_origin) }.as_bool());
        assert_eq!(bounds[0], f64::from(screen_origin.x));
        assert_eq!(bounds[1], f64::from(screen_origin.y));
        // SAFETY: root is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let simple = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(root) };
        let mut options = ProviderOptions::default();
        assert_eq!(
            // SAFETY: root is live; options is a valid out pointer.
            unsafe { (simple.ProviderOptions)(root, &mut options) },
            S_OK
        );
        assert_eq!(options, ProviderOptions_ServerSideProvider);
        let mut host: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: root is live; host is a valid out pointer.
            unsafe { (simple.HostRawElementProvider)(root, &mut host) },
            S_OK
        );
        assert!(!host.is_null(), "root exposes the host provider");
        release(host);
        assert!(get_pattern(root, UIA_InvokePatternId).is_null());
        assert_eq!(
            query(root, <IInvokeProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(release(root), 0);

        // Save button.
        let save = provider(&fixture, SAVE);
        assert_eq!(
            take_i4(get_property(save, UIA_ControlTypePropertyId)),
            UIA_ButtonControlTypeId.0
        );
        assert_eq!(read_name(save), "Save");
        assert_eq!(
            take_bstr(get_property(save, UIA_HelpTextPropertyId)),
            "Ctrl+S"
        );
        assert_eq!(
            take_bstr(get_property(save, UIA_FullDescriptionPropertyId)),
            "Ctrl+S"
        );
        assert!(take_bool(get_property(save, UIA_IsEnabledPropertyId)));
        assert!(take_bool(get_property(
            save,
            UIA_IsKeyboardFocusablePropertyId
        )));
        assert!(take_bool(get_property(
            save,
            UIA_HasKeyboardFocusPropertyId
        )));
        assert!(!take_bool(get_property(save, UIA_IsOffscreenPropertyId)));
        assert!(take_bool(get_property(
            save,
            UIA_IsControlElementPropertyId
        )));
        assert!(take_bool(get_property(
            save,
            UIA_IsContentElementPropertyId
        )));
        assert!(take_bool(get_property(
            save,
            UIA_IsInvokePatternAvailablePropertyId
        )));
        assert!(!take_bool(get_property(
            save,
            UIA_IsValuePatternAvailablePropertyId
        )));
        assert!(!take_bool(get_property(
            save,
            UIA_IsTogglePatternAvailablePropertyId
        )));
        assert!(!take_bool(get_property(
            save,
            UIA_IsSelectionItemPatternAvailablePropertyId
        )));
        assert!(!take_bool(get_property(save, UIA_IsDialogPropertyId)));
        assert!(is_not_supported(get_property(save, UIA_PROPERTY_ID(39999))));
        let bounds = take_rect(get_property(save, UIA_BoundingRectanglePropertyId));
        assert_eq!(bounds[0], f64::from(screen_origin.x) + 10.0);
        assert_eq!(bounds[1], f64::from(screen_origin.y) + 10.0);
        assert_eq!(bounds[2], 80.0);
        assert_eq!(bounds[3], 28.0);
        // BoundingRectangle also works through the Fragment interface.
        let fragment =
            query(save, <IRawElementProviderFragment as Interface>::IID).expect("fragment");
        // SAFETY: fragment is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let fragment_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(fragment) };
        let mut fragment_rect = WinUiaRect::default();
        assert_eq!(
            // SAFETY: fragment is live; fragment_rect is a valid out pointer.
            unsafe { (fragment_vtbl.BoundingRectangle)(fragment, &mut fragment_rect) },
            S_OK
        );
        assert_eq!(fragment_rect.left, bounds[0]);
        assert_eq!(fragment_rect.width, 80.0);
        assert_eq!(release(fragment), 1);
        assert_eq!(release(save), 0);

        // Text input: value + help text.
        let symbol = provider(&fixture, SYMBOL);
        assert_eq!(
            take_i4(get_property(symbol, UIA_ControlTypePropertyId)),
            UIA_EditControlTypeId.0
        );
        assert_eq!(read_name(symbol), "Symbol");
        assert_eq!(
            take_bstr(get_property(symbol, UIA_HelpTextPropertyId)),
            "Trading symbol"
        );
        assert_eq!(
            take_bstr(get_property(symbol, UIA_ValueValuePropertyId)),
            "BTCUSD"
        );
        assert!(!take_bool(get_property(
            symbol,
            UIA_ValueIsReadOnlyPropertyId
        )));
        assert!(take_bool(get_property(
            symbol,
            UIA_IsValuePatternAvailablePropertyId
        )));
        assert_eq!(release(symbol), 0);

        // Read-only text input.
        let locked = provider(&fixture, LOCKED);
        assert!(take_bool(get_property(
            locked,
            UIA_ValueIsReadOnlyPropertyId
        )));
        assert_eq!(
            take_bstr(get_property(locked, UIA_ValueValuePropertyId)),
            "fixed"
        );
        assert_eq!(release(locked), 0);

        // Disabled button.
        let disabled = provider(&fixture, DISABLED);
        assert!(!take_bool(get_property(disabled, UIA_IsEnabledPropertyId)));
        assert_eq!(release(disabled), 0);

        // Checkbox.
        let grid = provider(&fixture, GRID);
        assert_eq!(
            take_i4(get_property(grid, UIA_ControlTypePropertyId)),
            UIA_CheckBoxControlTypeId.0
        );
        assert!(take_bool(get_property(
            grid,
            UIA_IsTogglePatternAvailablePropertyId
        )));
        assert_eq!(
            take_i4(get_property(grid, UIA_ToggleToggleStatePropertyId)),
            ToggleState_On.0
        );
        assert_eq!(release(grid), 0);

        // Tab list + tabs.
        let tabs = provider(&fixture, TABS);
        assert_eq!(
            take_i4(get_property(tabs, UIA_ControlTypePropertyId)),
            UIA_GroupControlTypeId.0
        );
        assert_eq!(release(tabs), 0);
        let tab_a = provider(&fixture, TAB_A);
        assert_eq!(
            take_i4(get_property(tab_a, UIA_ControlTypePropertyId)),
            UIA_TabItemControlTypeId.0
        );
        assert!(take_bool(get_property(
            tab_a,
            UIA_SelectionItemIsSelectedPropertyId
        )));
        assert!(take_bool(get_property(
            tab_a,
            UIA_IsSelectionItemPatternAvailablePropertyId
        )));
        assert_eq!(release(tab_a), 0);
        let tab_b = provider(&fixture, TAB_B);
        assert!(!take_bool(get_property(
            tab_b,
            UIA_SelectionItemIsSelectedPropertyId
        )));
        assert_eq!(release(tab_b), 0);

        // List + list items.
        let list = provider(&fixture, LIST);
        assert_eq!(
            take_i4(get_property(list, UIA_ControlTypePropertyId)),
            UIA_ListControlTypeId.0
        );
        assert_eq!(release(list), 0);
        let row_a = provider(&fixture, ROW_A);
        assert_eq!(
            take_i4(get_property(row_a, UIA_ControlTypePropertyId)),
            UIA_ListItemControlTypeId.0
        );
        assert!(take_bool(get_property(
            row_a,
            UIA_SelectionItemIsSelectedPropertyId
        )));
        assert_eq!(release(row_a), 0);

        // Combo box and text label.
        let combo = provider(&fixture, COMBO);
        assert_eq!(
            take_i4(get_property(combo, UIA_ControlTypePropertyId)),
            UIA_ComboBoxControlTypeId.0
        );
        assert_eq!(
            take_bstr(get_property(combo, UIA_ValueValuePropertyId)),
            "1m"
        );
        assert_eq!(release(combo), 0);
        let label = provider(&fixture, LABEL);
        assert_eq!(
            take_i4(get_property(label, UIA_ControlTypePropertyId)),
            UIA_TextControlTypeId.0
        );
        assert_eq!(read_name(label), "Status");
        assert!(is_not_supported(get_property(
            label,
            UIA_HelpTextPropertyId
        )));
        assert_eq!(release(label), 0);
    }

    #[test]
    fn invoke_pattern_queues_actions_and_checks_state() {
        let fixture = Fixture::new("UIA invoke test", sample_tree());

        let save = provider(&fixture, SAVE);
        let invoke = get_pattern(save, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        let queried = query(save, <IInvokeProvider as Interface>::IID).expect("invoke interface");
        assert!(!queried.is_null());
        // SAFETY: invoke is a live IInvokeProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let invoke_vtbl = unsafe { vtbl_of::<IInvokeProvider_Vtbl>(invoke) };
        // SAFETY: invoke is a live IInvokeProvider pointer.
        assert_eq!(unsafe { (invoke_vtbl.Invoke)(invoke) }, S_OK);
        assert_eq!(release(invoke), 0);
        assert_eq!(release(queried), 1);
        assert_eq!(release(save), 0);

        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::new(SAVE, UiaAction::Invoke)]
        );
        assert!(fixture.bridge.poll_actions().is_empty());

        // Disabled button: pattern is exposed, invocation fails with ELEMENTNOTENABLED.
        let disabled = provider(&fixture, DISABLED);
        let invoke = get_pattern(disabled, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        // SAFETY: invoke is a live IInvokeProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let invoke_vtbl = unsafe { vtbl_of::<IInvokeProvider_Vtbl>(invoke) };
        assert_eq!(
            // SAFETY: invoke is a live IInvokeProvider pointer.
            unsafe { (invoke_vtbl.Invoke)(invoke) },
            uia_hresult(UIA_E_ELEMENTNOTENABLED)
        );
        assert_eq!(release(invoke), 0);
        assert_eq!(release(disabled), 0);
        assert!(fixture.bridge.poll_actions().is_empty());

        // Node without Invoke: no pattern pointer, QueryInterface refuses.
        let symbol = provider(&fixture, SYMBOL);
        assert!(get_pattern(symbol, UIA_InvokePatternId).is_null());
        assert_eq!(
            query(symbol, <IInvokeProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(release(symbol), 0);

        // Removing the action from the tree disables an already-handed-out provider.
        let save = provider(&fixture, SAVE);
        let invoke = get_pattern(save, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        let mut tree = sample_tree();
        tree.nodes[1].actions.clear();
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));
        // SAFETY: invoke is a live IInvokeProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let invoke_vtbl = unsafe { vtbl_of::<IInvokeProvider_Vtbl>(invoke) };
        assert_eq!(
            // SAFETY: invoke is a live IInvokeProvider pointer.
            unsafe { (invoke_vtbl.Invoke)(invoke) },
            uia_hresult(UIA_E_NOTSUPPORTED)
        );
        assert_eq!(release(invoke), 0);
        assert_eq!(release(save), 0);
        assert!(fixture.bridge.poll_actions().is_empty());
    }

    #[test]
    fn value_pattern_reads_and_writes_values() {
        let fixture = Fixture::new("UIA value test", sample_tree());
        let target = wide("ETHUSDT");

        let symbol = provider(&fixture, SYMBOL);
        let value = get_pattern(symbol, UIA_ValuePatternId);
        assert!(!value.is_null());
        // SAFETY: value is a live IValueProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let value_vtbl = unsafe { vtbl_of::<IValueProvider_Vtbl>(value) };

        let mut text: *mut c_void = ptr::null_mut();
        // SAFETY: value is live; text is a valid out pointer for a BSTR.
        assert_eq!(unsafe { (value_vtbl.Value)(value, &mut text) }, S_OK);
        assert!(!text.is_null());
        // SAFETY: text is an owned BSTR produced by our provider.
        let current = unsafe { BSTR::from_raw(text.cast::<u16>().cast_const()) };
        assert_eq!(current.display().to_string(), "BTCUSD");

        let mut read_only = BOOL(0);
        assert_eq!(
            // SAFETY: value is live; read_only is a valid out pointer.
            unsafe { (value_vtbl.IsReadOnly)(value, &mut read_only) },
            S_OK
        );
        assert!(!read_only.as_bool());

        // SAFETY: value is live; target is a valid NUL-terminated UTF-16 string.
        let hr = unsafe { (value_vtbl.SetValue)(value, PCWSTR(target.as_ptr())) };
        assert_eq!(hr, S_OK);
        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::set_value(SYMBOL, "ETHUSDT")]
        );

        assert_eq!(
            // Null string is rejected as invalid input.
            // SAFETY: value is live; a null PCWSTR is explicitly handled by the provider.
            unsafe { (value_vtbl.SetValue)(value, PCWSTR::null()) },
            E_INVALIDARG
        );
        assert!(fixture.bridge.poll_actions().is_empty());

        // Overlong input is capped instead of reading unbounded caller memory.
        let overlong: Vec<u16> = std::iter::repeat_n(u16::from(b'x'), MAX_SET_VALUE_UNITS + 500)
            .chain(std::iter::once(0))
            .collect();
        assert_eq!(
            // SAFETY: value is live; overlong is NUL-terminated.
            unsafe { (value_vtbl.SetValue)(value, PCWSTR(overlong.as_ptr())) },
            S_OK
        );
        let requests = fixture.bridge.poll_actions();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].action, UiaAction::SetValue);
        assert_eq!(
            requests[0].value.as_deref().map(str::len),
            Some(MAX_SET_VALUE_UNITS)
        );

        assert_eq!(release(value), 0);
        assert_eq!(release(symbol), 0);

        // Read-only input: exposed, but SetValue fails and queues nothing.
        let locked = provider(&fixture, LOCKED);
        let value = get_pattern(locked, UIA_ValuePatternId);
        assert!(!value.is_null());
        // SAFETY: value is a live IValueProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let value_vtbl = unsafe { vtbl_of::<IValueProvider_Vtbl>(value) };
        let mut read_only = BOOL(0);
        assert_eq!(
            // SAFETY: value is live; read_only is a valid out pointer.
            unsafe { (value_vtbl.IsReadOnly)(value, &mut read_only) },
            S_OK
        );
        assert!(read_only.as_bool());
        assert_eq!(
            // SAFETY: value is live; target is a valid NUL-terminated UTF-16 string.
            unsafe { (value_vtbl.SetValue)(value, PCWSTR(target.as_ptr())) },
            uia_hresult(UIA_E_INVALIDOPERATION)
        );
        assert!(fixture.bridge.poll_actions().is_empty());
        assert_eq!(release(value), 0);
        assert_eq!(release(locked), 0);

        // Disabled editable input refuses SetValue with ELEMENTNOTENABLED.
        let mut tree = sample_tree();
        tree.nodes[2].enabled = false;
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));
        let symbol = provider(&fixture, SYMBOL);
        let value = get_pattern(symbol, UIA_ValuePatternId);
        assert!(!value.is_null());
        // SAFETY: value is a live IValueProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let value_vtbl = unsafe { vtbl_of::<IValueProvider_Vtbl>(value) };
        assert_eq!(
            // SAFETY: value is live; target is a valid NUL-terminated UTF-16 string.
            unsafe { (value_vtbl.SetValue)(value, PCWSTR(target.as_ptr())) },
            uia_hresult(UIA_E_ELEMENTNOTENABLED)
        );
        assert_eq!(release(value), 0);
        assert_eq!(release(symbol), 0);
        assert!(fixture.bridge.poll_actions().is_empty());

        // Button does not expose the value pattern.
        let save = provider(&fixture, SAVE);
        assert!(get_pattern(save, UIA_ValuePatternId).is_null());
        assert_eq!(
            query(save, <IValueProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(release(save), 0);
    }

    #[test]
    fn toggle_and_selection_patterns_queue_actions() {
        let fixture = Fixture::new("UIA toggle select test", sample_tree());

        // Checkbox toggle.
        let grid = provider(&fixture, GRID);
        let toggle = get_pattern(grid, UIA_TogglePatternId);
        assert!(!toggle.is_null());
        // SAFETY: toggle is a live IToggleProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let toggle_vtbl = unsafe { vtbl_of::<IToggleProvider_Vtbl>(toggle) };
        let mut state = ToggleState_Off;
        assert_eq!(
            // SAFETY: toggle is live; state is a valid out pointer.
            unsafe { (toggle_vtbl.ToggleState)(toggle, &mut state) },
            S_OK
        );
        assert_eq!(state, ToggleState_On);
        // SAFETY: toggle is live.
        assert_eq!(unsafe { (toggle_vtbl.Toggle)(toggle) }, S_OK);
        assert_eq!(release(toggle), 0);
        assert_eq!(release(grid), 0);
        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::new(GRID, UiaAction::Toggle)]
        );

        // Unchecked and indeterminate toggle states.
        let mut tree = sample_tree();
        tree.nodes[5].checked = Some(false);
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));
        let grid = provider(&fixture, GRID);
        assert_eq!(
            take_i4(get_property(grid, UIA_ToggleToggleStatePropertyId)),
            ToggleState_Off.0
        );
        let toggle = get_pattern(grid, UIA_TogglePatternId);
        // SAFETY: toggle is a live IToggleProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let toggle_vtbl = unsafe { vtbl_of::<IToggleProvider_Vtbl>(toggle) };
        let mut state = ToggleState_On;
        assert_eq!(
            // SAFETY: toggle is live; state is a valid out pointer.
            unsafe { (toggle_vtbl.ToggleState)(toggle, &mut state) },
            S_OK
        );
        assert_eq!(state, ToggleState_Off);
        assert_eq!(release(toggle), 0);
        assert_eq!(release(grid), 0);

        let mut tree = sample_tree();
        tree.nodes[5].checked = None;
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));
        let grid = provider(&fixture, GRID);
        assert_eq!(
            take_i4(get_property(grid, UIA_ToggleToggleStatePropertyId)),
            ToggleState_Indeterminate.0
        );
        assert_eq!(release(grid), 0);

        // SelectionItem on a list row.
        let row = provider(&fixture, ROW_A);
        let select = get_pattern(row, UIA_SelectionItemPatternId);
        assert!(!select.is_null());
        // SAFETY: select is a live ISelectionItemProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let select_vtbl = unsafe { vtbl_of::<ISelectionItemProvider_Vtbl>(select) };
        let mut selected = BOOL(0);
        assert_eq!(
            // SAFETY: select is live; selected is a valid out pointer.
            unsafe { (select_vtbl.IsSelected)(select, &mut selected) },
            S_OK
        );
        assert!(selected.as_bool());
        // SAFETY: select is live.
        assert_eq!(unsafe { (select_vtbl.Select)(select) }, S_OK);
        assert_eq!(
            // SAFETY: select is live; single-selection containers reject add/remove.
            unsafe { (select_vtbl.AddToSelection)(select) },
            uia_hresult(UIA_E_INVALIDOPERATION)
        );
        assert_eq!(
            // SAFETY: select is live.
            unsafe { (select_vtbl.RemoveFromSelection)(select) },
            uia_hresult(UIA_E_INVALIDOPERATION)
        );
        let mut container: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: select is live; container is a valid out pointer.
            unsafe { (select_vtbl.SelectionContainer)(select, &mut container) },
            S_OK
        );
        assert!(!container.is_null());
        assert_eq!(read_name(container), "Watchlist");
        // SAFETY: container is a live provider returned by SelectionContainer.
        let container_fragment = query(container, <IRawElementProviderFragment as Interface>::IID)
            .expect("container exposes fragment");
        assert_eq!(release(container_fragment), 1);
        assert_eq!(release(container), 0);
        assert_eq!(release(select), 0);
        assert_eq!(release(row), 0);
        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::new(ROW_A, UiaAction::Select)]
        );

        // Tab selection reports the selected flag and queues Select.
        let tab = provider(&fixture, TAB_B);
        let select = get_pattern(tab, UIA_SelectionItemPatternId);
        assert!(!select.is_null());
        // SAFETY: select is a live ISelectionItemProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let select_vtbl = unsafe { vtbl_of::<ISelectionItemProvider_Vtbl>(select) };
        let mut selected = BOOL(1);
        assert_eq!(
            // SAFETY: select is live; selected is a valid out pointer.
            unsafe { (select_vtbl.IsSelected)(select, &mut selected) },
            S_OK
        );
        assert!(!selected.as_bool());
        // SAFETY: select is live.
        assert_eq!(unsafe { (select_vtbl.Select)(select) }, S_OK);
        assert_eq!(release(select), 0);
        assert_eq!(release(tab), 0);
        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::new(TAB_B, UiaAction::Select)]
        );

        // Containers do not expose SelectionItem themselves.
        let list = provider(&fixture, LIST);
        assert!(get_pattern(list, UIA_SelectionItemPatternId).is_null());
        assert_eq!(
            query(list, <ISelectionItemProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(release(list), 0);
    }

    #[test]
    fn navigation_matches_tree_and_root_methods_work() {
        let fixture = Fixture::new("UIA navigation test", sample_tree());

        let root = provider(&fixture, ROOT);
        let fragment =
            query(root, <IRawElementProviderFragment as Interface>::IID).expect("fragment");
        // SAFETY: fragment is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let fragment_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(fragment) };

        let mut child: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment is live; child is a valid out pointer.
            unsafe { (fragment_vtbl.Navigate)(fragment, NavigateDirection_FirstChild, &mut child) },
            S_OK
        );
        assert!(!child.is_null());
        assert_eq!(read_name(child), "Save");
        // The navigated provider must QI to IRawElementProviderSimple.
        let child_simple =
            query(child, <IRawElementProviderSimple as Interface>::IID).expect("simple");
        assert_eq!(release(child_simple), 1);
        assert_eq!(release(child), 0);
        assert_eq!(release(fragment), 1);
        assert_eq!(release(root), 0);

        // Fresh root provider for the rest of the navigation checks.
        let root = provider(&fixture, ROOT);
        let fragment =
            query(root, <IRawElementProviderFragment as Interface>::IID).expect("fragment");
        // SAFETY: fragment is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let fragment_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(fragment) };

        // Sibling walk: Save -> Symbol -> Save; first child has no previous sibling.
        let mut save: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment is live; save is a valid out pointer.
            unsafe { (fragment_vtbl.Navigate)(fragment, NavigateDirection_FirstChild, &mut save) },
            S_OK
        );
        assert_eq!(read_name(save), "Save");
        // SAFETY: save is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let save_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(save) };
        let mut next: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; next is a valid out pointer.
            unsafe { (save_vtbl.Navigate)(save, NavigateDirection_NextSibling, &mut next) },
            S_OK
        );
        assert_eq!(read_name(next), "Symbol");
        // SAFETY: next is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let next_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(next) };
        let mut back: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: next is live; back is a valid out pointer.
            unsafe { (next_vtbl.Navigate)(next, NavigateDirection_PreviousSibling, &mut back) },
            S_OK
        );
        assert_eq!(read_name(back), "Save");
        let mut none: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; none is a valid out pointer.
            unsafe { (save_vtbl.Navigate)(save, NavigateDirection_PreviousSibling, &mut none) },
            S_OK
        );
        assert!(none.is_null());

        // Parent of Save is the root window; Parent of root is null.
        let mut parent: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; parent is a valid out pointer.
            unsafe { (save_vtbl.Navigate)(save, NavigateDirection_Parent, &mut parent) },
            S_OK
        );
        assert_eq!(read_name(parent), "UIA navigation test");
        let mut root_parent: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment (root) is live; root_parent is a valid out pointer.
            unsafe {
                (fragment_vtbl.Navigate)(fragment, NavigateDirection_Parent, &mut root_parent)
            },
            S_OK
        );
        assert!(root_parent.is_null());

        // LastChild is Label; FragmentRoot of a child is the root.
        let mut last: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment is live; last is a valid out pointer.
            unsafe { (fragment_vtbl.Navigate)(fragment, NavigateDirection_LastChild, &mut last) },
            S_OK
        );
        assert_eq!(read_name(last), "Status");
        let mut root_again: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; root_again is a valid out pointer.
            unsafe { (save_vtbl.FragmentRoot)(save, &mut root_again) },
            S_OK
        );
        assert!(!root_again.is_null());
        assert_eq!(read_name(root_again), "UIA navigation test");
        let root_again_root = query(
            root_again,
            <IRawElementProviderFragmentRoot as Interface>::IID,
        )
        .expect("fragment root");
        assert_eq!(release(root_again_root), 1);
        assert_eq!(release(root_again), 0);

        // Embedded fragment roots are empty.
        let mut embedded: *mut SAFEARRAY = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; embedded is a valid out pointer.
            unsafe { (save_vtbl.GetEmbeddedFragmentRoots)(save, &mut embedded) },
            S_OK
        );
        assert!(embedded.is_null());

        // Invalid direction is rejected.
        let mut bad: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: save is live; bad is a valid out pointer; 99 is not a NavigateDirection.
            unsafe { (save_vtbl.Navigate)(save, NavigateDirection(99), &mut bad) },
            E_INVALIDARG
        );
        assert!(bad.is_null());

        // FragmentRoot root interface: GetFocus and ElementProviderFromPoint.
        let fragment_root = query(root, <IRawElementProviderFragmentRoot as Interface>::IID)
            .expect("fragment root interface");
        // SAFETY: fragment_root is a live IRawElementProviderFragmentRoot_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let root_vtbl = unsafe { vtbl_of::<IRawElementProviderFragmentRoot_Vtbl>(fragment_root) };
        let mut focused: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment_root is live; focused is a valid out pointer.
            unsafe { (root_vtbl.GetFocus)(fragment_root, &mut focused) },
            S_OK
        );
        assert!(!focused.is_null());
        assert_eq!(read_name(focused), "Save");
        assert_eq!(release(focused), 0);

        // Hit test: client point inside the Symbol text input.
        let mut point = POINT { x: 120, y: 20 };
        // SAFETY: fixture window is live; point is a valid in/out POINT.
        assert!(unsafe { ClientToScreen(fixture.hwnd(), &mut point) }.as_bool());
        let mut hit: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment_root is live; hit is a valid out pointer.
            unsafe {
                (root_vtbl.ElementProviderFromPoint)(
                    fragment_root,
                    f64::from(point.x),
                    f64::from(point.y),
                    &mut hit,
                )
            },
            S_OK
        );
        assert_eq!(read_name(hit), "Symbol");
        assert_eq!(release(hit), 0);

        // Hit test on a nested tab (inside Tabs group, inside root).
        let mut point = POINT { x: 150, y: 100 };
        // SAFETY: fixture window is live; point is a valid in/out POINT.
        assert!(unsafe { ClientToScreen(fixture.hwnd(), &mut point) }.as_bool());
        let mut hit: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment_root is live; hit is a valid out pointer.
            unsafe {
                (root_vtbl.ElementProviderFromPoint)(
                    fragment_root,
                    f64::from(point.x),
                    f64::from(point.y),
                    &mut hit,
                )
            },
            S_OK
        );
        assert_eq!(read_name(hit), "Appearance");
        assert_eq!(release(hit), 0);

        // Hit test outside every node falls back to the root provider.
        let mut hit: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment_root is live; hit is a valid out pointer.
            unsafe { (root_vtbl.ElementProviderFromPoint)(fragment_root, 1.0e9, 1.0e9, &mut hit) },
            S_OK
        );
        assert_eq!(read_name(hit), "UIA navigation test");
        assert_eq!(release(hit), 0);

        // Fragment root QI is refused on child nodes.
        assert_eq!(
            query(save, <IRawElementProviderFragmentRoot as Interface>::IID),
            Err(E_NOINTERFACE)
        );

        // SetFocus queues Focus for focusable enabled nodes and validates the rest.
        // SAFETY: save is live.
        assert_eq!(unsafe { (save_vtbl.SetFocus)(save) }, S_OK);
        assert_eq!(
            fixture.bridge.poll_actions(),
            vec![UiaActionRequest::focus(SAVE)]
        );
        let disabled = create_provider(fixture.runtime(), DISABLED, FRAGMENT_HEAD);
        // SAFETY: disabled is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let disabled_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(disabled) };
        assert_eq!(
            // SAFETY: disabled is live.
            unsafe { (disabled_vtbl.SetFocus)(disabled) },
            uia_hresult(UIA_E_ELEMENTNOTENABLED)
        );
        let label = create_provider(fixture.runtime(), LABEL, FRAGMENT_HEAD);
        // SAFETY: label is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let label_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(label) };
        assert_eq!(
            // SAFETY: label is live.
            unsafe { (label_vtbl.SetFocus)(label) },
            uia_hresult(UIA_E_NOTSUPPORTED)
        );
        assert!(fixture.bridge.poll_actions().is_empty());

        assert_eq!(release(disabled), 0);
        assert_eq!(release(label), 0);
        assert_eq!(release(last), 0);
        assert_eq!(release(next), 0);
        assert_eq!(release(back), 0);
        assert_eq!(release(save), 0);
        assert_eq!(release(parent), 0);
        assert_eq!(release(fragment_root), 2);
        assert_eq!(release(fragment), 1);
        assert_eq!(release(root), 0);
    }

    #[test]
    fn runtime_ids_are_stable_and_cover_the_full_node_id() {
        let fixture = Fixture::new("UIA runtime id test", sample_tree());
        let save = provider(&fixture, SAVE);
        let fragment =
            query(save, <IRawElementProviderFragment as Interface>::IID).expect("fragment");
        // SAFETY: fragment is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let fragment_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(fragment) };
        let read_runtime_id = || {
            let mut array: *mut SAFEARRAY = ptr::null_mut();
            assert_eq!(
                // SAFETY: fragment is live; array is a valid out pointer.
                unsafe { (fragment_vtbl.GetRuntimeId)(fragment, &mut array) },
                S_OK
            );
            assert!(!array.is_null());
            let mut values = [0i32; 3];
            for (index, slot) in values.iter_mut().enumerate() {
                let position = index as i32;
                // SAFETY: array is a live VT_I4 SAFEARRAY of length 3; slot is a valid out pointer.
                let result = unsafe {
                    SafeArrayGetElement(array.cast_const(), &position, (slot as *mut i32).cast())
                };
                assert!(result.is_ok());
            }
            // SAFETY: array was created by the provider and is released here.
            assert!(unsafe { SafeArrayDestroy(array.cast_const()) }.is_ok());
            values
        };
        let first = read_runtime_id();
        let second = read_runtime_id();
        assert_eq!(first, second, "runtime id is stable across calls");
        assert_eq!(first, [UiaAppendRuntimeId as i32, 0, SAVE as i32]);
        assert_eq!(release(fragment), 1);
        assert_eq!(release(save), 0);

        // Direct check of the full 64-bit encoding.
        let array = runtime_id_array(0x0000_0002_0000_0005);
        assert!(!array.is_null());
        let mut values = [0i32; 3];
        for (index, slot) in values.iter_mut().enumerate() {
            let position = index as i32;
            // SAFETY: array is live; slot is a valid out pointer.
            let result = unsafe {
                SafeArrayGetElement(array.cast_const(), &position, (slot as *mut i32).cast())
            };
            assert!(result.is_ok());
        }
        // SAFETY: array is owned by this test.
        assert!(unsafe { SafeArrayDestroy(array.cast_const()) }.is_ok());
        assert_eq!(values, [UiaAppendRuntimeId as i32, 2, 5]);
    }

    #[test]
    fn providers_observe_tree_updates() {
        let fixture = Fixture::new("UIA update test", sample_tree());
        let save = provider(&fixture, SAVE);
        assert_eq!(read_name(save), "Save");
        assert!(take_bool(get_property(
            save,
            UIA_HasKeyboardFocusPropertyId
        )));

        let mut tree = sample_tree();
        let save_node = tree
            .nodes
            .iter_mut()
            .find(|node| node.id == SAVE)
            .expect("save node");
        save_node.name = "Save all".to_owned();
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SYMBOL)).expect("valid"));

        // Existing providers read the current tree.
        assert_eq!(read_name(save), "Save all");
        assert!(!take_bool(get_property(
            save,
            UIA_HasKeyboardFocusPropertyId
        )));

        // Root GetFocus follows the new focus.
        let root = provider(&fixture, ROOT);
        let fragment_root = query(root, <IRawElementProviderFragmentRoot as Interface>::IID)
            .expect("fragment root");
        // SAFETY: fragment_root is a live IRawElementProviderFragmentRoot_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let root_vtbl = unsafe { vtbl_of::<IRawElementProviderFragmentRoot_Vtbl>(fragment_root) };
        let mut focused: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: fragment_root is live; focused is a valid out pointer.
            unsafe { (root_vtbl.GetFocus)(fragment_root, &mut focused) },
            S_OK
        );
        assert_eq!(read_name(focused), "Symbol");

        assert_eq!(release(focused), 0);
        assert_eq!(release(fragment_root), 1);
        assert_eq!(release(root), 0);
        assert_eq!(release(save), 0);
    }

    #[test]
    fn removed_node_providers_report_element_not_available() {
        let fixture = Fixture::new("UIA removal test", sample_tree());
        let row = provider(&fixture, ROW_B);
        let select = get_pattern(row, UIA_SelectionItemPatternId);
        assert!(!select.is_null());
        let mut tree = sample_tree();
        tree.nodes.retain(|node| node.id != ROW_B);
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));

        // SAFETY: row is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let simple = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(row) };
        let mut variant = VARIANT::default();
        assert_eq!(
            // SAFETY: row is a live provider object; variant is a valid out pointer.
            unsafe { (simple.GetPropertyValue)(row, UIA_NamePropertyId, &mut variant) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert_eq!(
            // SAFETY: row is a live provider object; variant is a valid out pointer.
            unsafe {
                (simple.GetPropertyValue)(row, UIA_IsInvokePatternAvailablePropertyId, &mut variant)
            },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        let mut pattern: *mut c_void = ptr::null_mut();
        assert_eq!(
            // SAFETY: row is live; pattern is a valid out pointer.
            unsafe { (simple.GetPatternProvider)(row, UIA_SelectionItemPatternId, &mut pattern) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(pattern.is_null());
        assert_eq!(
            query(row, <ISelectionItemProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        // SAFETY: select is a live ISelectionItemProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let select_vtbl = unsafe { vtbl_of::<ISelectionItemProvider_Vtbl>(select) };
        assert_eq!(
            // SAFETY: select remains a live provider object while row holds a reference.
            unsafe { (select_vtbl.Select)(select) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert_eq!(release(select), 0);
        assert_eq!(release(row), 0);
        assert!(fixture.bridge.poll_actions().is_empty());

        // Disabling a node blocks its previously handed-out Invoke provider.
        let save = provider(&fixture, SAVE);
        let invoke = get_pattern(save, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        let mut tree = sample_tree();
        let node = tree
            .nodes
            .iter_mut()
            .find(|node| node.id == SAVE)
            .expect("save node");
        node.enabled = false;
        fixture.set(UiaTree::with_focused(tree.nodes, Some(SAVE)).expect("valid"));
        // SAFETY: invoke is a live IInvokeProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let invoke_vtbl = unsafe { vtbl_of::<IInvokeProvider_Vtbl>(invoke) };
        assert_eq!(
            // SAFETY: invoke is live.
            unsafe { (invoke_vtbl.Invoke)(invoke) },
            uia_hresult(UIA_E_ELEMENTNOTENABLED)
        );
        assert_eq!(release(invoke), 0);
        assert_eq!(release(save), 0);
        assert!(fixture.bridge.poll_actions().is_empty());
    }

    #[test]
    fn refcounts_and_query_interface_edge_cases() {
        let fixture = Fixture::new("UIA refcount test", sample_tree());
        let provider = provider(&fixture, SAVE);

        assert_eq!(add_ref(provider), 2);
        assert_eq!(add_ref(provider), 3);
        assert_eq!(release(provider), 2);

        // QueryInterface for IUnknown returns the canonical simple head.
        let unknown = query(provider, <IUnknown as Interface>::IID).expect("IUnknown");
        assert_eq!(unknown, provider);
        assert_eq!(add_ref(unknown), 4);
        assert_eq!(release(unknown), 3);

        // QueryInterface for an unsupported interface.
        let bogus = GUID::from_u128(0x1234_5678_9abc_def0_1234_5678_9abc_def0);
        assert_eq!(query(provider, bogus), Err(E_NOINTERFACE));

        // QueryInterface with a null out pointer returns E_POINTER.
        // SAFETY: provider is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let vtbl = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(provider) };
        assert_eq!(
            // SAFETY: provider is live; a null out pointer is explicitly rejected.
            unsafe {
                (vtbl.base__.QueryInterface)(
                    provider,
                    &<IUnknown as Interface>::IID,
                    ptr::null_mut(),
                )
            },
            E_POINTER
        );

        // Querying IUnknown through a second interface head of the same object returns the same
        // canonical pointer.
        let invoke_on_same = query(provider, <IInvokeProvider as Interface>::IID).expect("invoke");
        assert!(!invoke_on_same.is_null());
        let canonical = query(invoke_on_same, <IUnknown as Interface>::IID).expect("IUnknown");
        assert_eq!(canonical, provider);
        assert_eq!(release(canonical), 4);
        assert_eq!(release(invoke_on_same), 3);

        // GetPatternProvider creates a separate provider object with its own reference count.
        let invoke = get_pattern(provider, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        assert_ne!(invoke, provider);
        let invoke_unknown = query(invoke, <IUnknown as Interface>::IID).expect("IUnknown");
        assert!(!invoke_unknown.is_null());
        assert_eq!(release(invoke_unknown), 1);
        assert_eq!(release(invoke), 0);

        assert_eq!(release(provider), 2);
        assert_eq!(release(provider), 1);
        assert_eq!(release(provider), 0);

        assert_eq!(
            // Null this pointers never dereference and return E_INVALIDARG or E_POINTER.
            // SAFETY: null interface pointers are explicitly handled.
            unsafe {
                (vtbl.GetPropertyValue)(ptr::null_mut(), UIA_NamePropertyId, ptr::null_mut())
            },
            E_POINTER
        );
        let mut variant = VARIANT::default();
        assert_eq!(
            // SAFETY: null this pointer is explicitly handled; variant is valid.
            unsafe { (vtbl.GetPropertyValue)(ptr::null_mut(), UIA_NamePropertyId, &mut variant) },
            E_INVALIDARG
        );
        assert_eq!(
            // SAFETY: null this pointer is explicitly handled.
            unsafe { (vtbl.ProviderOptions)(ptr::null_mut(), ptr::null_mut()) },
            E_POINTER
        );
        let mut options = ProviderOptions::default();
        assert_eq!(
            // SAFETY: null this pointer is explicitly handled; options is valid.
            unsafe { (vtbl.ProviderOptions)(ptr::null_mut(), &mut options) },
            E_INVALIDARG
        );
    }

    #[test]
    fn wm_getobject_is_intercepted_only_for_attached_uia_root_requests() {
        let _window_guard = crate::tests::window_test_lock();
        let options = WindowOptions::popup("UIA object test", 320, 200);
        let window = WindowsWindow::create(&options).expect("window is created");
        let hwnd = HWND(window.raw_handle() as *mut c_void);
        let root_request = LPARAM(UiaRootObjectId as isize);

        // Without a bridge both UIA and MSAA requests fall through to DefWindowProcW.
        assert!(handle_wm_getobject(hwnd, WPARAM(0), root_request).is_none());
        assert!(handle_wm_getobject(hwnd, WPARAM(0), LPARAM(-4)).is_none());

        let bridge = UiaBridge::attach(window.raw_handle()).expect("bridge attaches");
        // Attached but without a tree: fall through.
        assert!(handle_wm_getobject(hwnd, WPARAM(0), root_request).is_none());

        bridge.update_tree(sample_tree()).expect("tree updates");
        // Non-UIA object ids (for example OBJID_CLIENT = -4) always fall through.
        assert!(handle_wm_getobject(hwnd, WPARAM(0), LPARAM(-4)).is_none());
        // The UIA root request is answered by UiaReturnRawElementProvider.
        let answered = handle_wm_getobject(hwnd, WPARAM(0), root_request);
        assert!(answered.is_some(), "UIA root request is answered");
        println!(
            "WM_GETOBJECT UiaRootObjectId answered with LRESULT={}",
            answered.map(|value| value.0).unwrap_or_default()
        );

        // Dropping the bridge restores the default fall-through.
        drop(bridge);
        assert!(handle_wm_getobject(hwnd, WPARAM(0), root_request).is_none());
    }

    #[test]
    fn providers_report_element_not_available_after_window_destroyed() {
        let fixture = Fixture::new("UIA destroyed test", sample_tree());
        let save = provider(&fixture, SAVE);
        let invoke = get_pattern(save, UIA_InvokePatternId);
        assert!(!invoke.is_null());
        let Fixture {
            bridge,
            window,
            _window_guard,
        } = fixture;
        drop(bridge);
        drop(window);

        // The object remains a valid COM object for the three base interfaces so UIA can release
        // it cleanly after the window is gone.
        let fragment = query(save, <IRawElementProviderFragment as Interface>::IID)
            .expect("fragment QI still succeeds after window destruction");
        assert!(!fragment.is_null());
        let same_simple = query(save, <IRawElementProviderSimple as Interface>::IID)
            .expect("simple QI still succeeds after window destruction");
        assert_eq!(same_simple, save);
        let unknown = query(save, <IUnknown as Interface>::IID)
            .expect("IUnknown QI still succeeds after window destruction");
        assert_eq!(unknown, save);
        // Pattern and FragmentRoot QueryInterface refuse a destroyed window.
        assert_eq!(
            query(save, <IInvokeProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(
            query(save, <IRawElementProviderFragmentRoot as Interface>::IID),
            Err(E_NOINTERFACE)
        );

        // ProviderOptions is static provider metadata and keeps answering.
        // SAFETY: save is a live IRawElementProviderSimple_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let simple = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(save) };
        let mut options = ProviderOptions::default();
        // SAFETY: save is a live provider object held by this test's reference; options is a valid out pointer.
        assert_eq!(
            unsafe { (simple.ProviderOptions)(save, &mut options) },
            S_OK
        );
        assert_eq!(options, ProviderOptions_ServerSideProvider);

        // Every simple data call reports UIA_E_ELEMENTNOTAVAILABLE.
        let mut variant = VARIANT::default();
        // SAFETY: save is a live provider object; variant is a valid out pointer.
        assert_eq!(
            unsafe { (simple.GetPropertyValue)(save, UIA_NamePropertyId, &mut variant) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        let mut pattern: *mut c_void = ptr::null_mut();
        // SAFETY: save is live; pattern is a valid out pointer.
        assert_eq!(
            unsafe { (simple.GetPatternProvider)(save, UIA_InvokePatternId, &mut pattern) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(pattern.is_null());
        let mut host: *mut c_void = ptr::null_mut();
        // SAFETY: save is live; host is a valid out pointer.
        assert_eq!(
            unsafe { (simple.HostRawElementProvider)(save, &mut host) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(host.is_null());

        // Every fragment data call reports UIA_E_ELEMENTNOTAVAILABLE too.
        // SAFETY: fragment is a live IRawElementProviderFragment_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let fragment_vtbl = unsafe { vtbl_of::<IRawElementProviderFragment_Vtbl>(fragment) };
        let mut child: *mut c_void = ptr::null_mut();
        // SAFETY: fragment is a live interface pointer held by this test; child is a valid out pointer.
        assert_eq!(
            unsafe { (fragment_vtbl.Navigate)(fragment, NavigateDirection_FirstChild, &mut child) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(child.is_null());
        let mut array: *mut SAFEARRAY = ptr::null_mut();
        // SAFETY: fragment is live; array is a valid out pointer.
        assert_eq!(
            unsafe { (fragment_vtbl.GetRuntimeId)(fragment, &mut array) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(array.is_null());
        let mut rect = WinUiaRect::default();
        // SAFETY: fragment is live; rect is a valid out pointer.
        assert_eq!(
            unsafe { (fragment_vtbl.BoundingRectangle)(fragment, &mut rect) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        let mut roots: *mut SAFEARRAY = ptr::null_mut();
        // SAFETY: fragment is live; roots is a valid out pointer.
        assert_eq!(
            unsafe { (fragment_vtbl.GetEmbeddedFragmentRoots)(fragment, &mut roots) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(roots.is_null());
        // SAFETY: fragment is a live interface pointer held by this test.
        assert_eq!(
            unsafe { (fragment_vtbl.SetFocus)(fragment) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        let mut root: *mut c_void = ptr::null_mut();
        // SAFETY: fragment is live; root is a valid out pointer.
        assert_eq!(
            unsafe { (fragment_vtbl.FragmentRoot)(fragment, &mut root) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert!(root.is_null());

        // A pattern interface obtained before destruction also reports the element as gone.
        // SAFETY: invoke is a live IInvokeProvider_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let invoke_vtbl = unsafe { vtbl_of::<IInvokeProvider_Vtbl>(invoke) };
        // SAFETY: invoke is a live IInvokeProvider pointer held by this test.
        assert_eq!(
            unsafe { (invoke_vtbl.Invoke)(invoke) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert_eq!(release(invoke), 0);
        assert_eq!(release(unknown), 3);
        assert_eq!(release(same_simple), 2);
        assert_eq!(release(fragment), 1);
        assert_eq!(release(save), 0);
    }

    #[test]
    fn providers_outliving_a_dropped_bridge_observe_window_destruction() {
        let fixture = Fixture::new("UIA outlive test", sample_tree());
        let runtime = Arc::clone(fixture.runtime());
        let save = provider(&fixture, SAVE);
        let handle = fixture.window.raw_handle();
        let Fixture {
            bridge,
            window,
            _window_guard,
        } = fixture;

        // Dropping the bridge stops WM_GETOBJECT answers, but the provider keeps its own Arc to
        // the runtime and still works while the window lives.
        drop(bridge);
        assert!(
            handle_wm_getobject(
                HWND(handle as *mut c_void),
                WPARAM(0),
                LPARAM(UiaRootObjectId as isize)
            )
            .is_none()
        );
        assert!(!runtime.is_destroyed());
        assert_eq!(read_name(save), "Save");

        // WM_NCDESTROY must still find and mark the runtime destroyed even though the bridge was
        // dropped before the window.
        drop(window);
        assert!(
            runtime.is_destroyed(),
            "WM_NCDESTROY marks runtimes whose bridge was already dropped"
        );
        assert!(runtime.hwnd().is_none());

        // SAFETY: save is a live IRawElementProviderSimple interface pointer held by this test; its first word points at that interface's static vtable.
        let simple = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(save) };
        let mut variant = VARIANT::default();
        // SAFETY: save is a live provider object held by this test; variant is a valid out pointer.
        assert_eq!(
            unsafe { (simple.GetPropertyValue)(save, UIA_NamePropertyId, &mut variant) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert_eq!(
            query(save, <IInvokeProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        assert_eq!(release(save), 0);
        // The weak registry records are gone after WM_NCDESTROY; dropping the last Arc is clean.
        drop(runtime);
    }

    #[test]
    fn destroyed_runtime_rejects_a_reused_window_handle() {
        let _window_guard = crate::tests::window_test_lock();
        let window =
            WindowsWindow::create(&WindowOptions::popup("UIA reused handle test", 320, 200))
                .expect("window is created");
        // Simulate a provider from an older destroyed window whose HWND value now belongs to
        // this live window: the destroyed flag must win over IsWindow.
        let runtime = Arc::new(UiaRuntime::new(window.raw_handle()));
        runtime.mark_destroyed();
        let hwnd = HWND(window.raw_handle() as *mut c_void);
        // SAFETY: IsWindow accepts any handle value; hwnd belongs to the live test window.
        assert!(unsafe { IsWindow(Some(hwnd)) }.as_bool());
        assert!(runtime.is_destroyed());
        assert!(runtime.hwnd().is_none());

        let save = create_provider(&runtime, SAVE, SIMPLE_HEAD);
        // SAFETY: save is a live IRawElementProviderSimple interface pointer held by this test; its first word points at that interface's static vtable.
        let simple = unsafe { vtbl_of::<IRawElementProviderSimple_Vtbl>(save) };
        let mut variant = VARIANT::default();
        // SAFETY: save is a live provider object; variant is a valid out pointer.
        assert_eq!(
            unsafe { (simple.GetPropertyValue)(save, UIA_NamePropertyId, &mut variant) },
            uia_hresult(UIA_E_ELEMENTNOTAVAILABLE)
        );
        assert_eq!(
            query(save, <IInvokeProvider as Interface>::IID),
            Err(E_NOINTERFACE)
        );
        // ProviderOptions keeps answering for a destroyed runtime.
        let mut options = ProviderOptions::default();
        // SAFETY: save is a live provider object; options is a valid out pointer.
        assert_eq!(
            unsafe { (simple.ProviderOptions)(save, &mut options) },
            S_OK
        );
        assert_eq!(options, ProviderOptions_ServerSideProvider);
        assert_eq!(release(save), 0);
    }

    #[test]
    fn element_provider_from_point_falls_back_to_root_for_invalid_coordinates() {
        let fixture = Fixture::new("UIA point test", sample_tree());
        let root = provider(&fixture, ROOT);
        let fragment_root = query(root, <IRawElementProviderFragmentRoot as Interface>::IID)
            .expect("fragment root interface");
        // SAFETY: fragment_root is a live IRawElementProviderFragmentRoot_Vtbl interface pointer held by this test (not yet released); its first word points at that interface's static vtable.
        let root_vtbl = unsafe { vtbl_of::<IRawElementProviderFragmentRoot_Vtbl>(fragment_root) };

        // Non-finite coordinates and values outside the i32 range must return the root provider
        // without being cast or passed to ScreenToClient.
        let cases = [
            (f64::NAN, 10.0),
            (10.0, f64::NAN),
            (f64::INFINITY, 10.0),
            (10.0, f64::NEG_INFINITY),
            (1.0e20, 10.0),
            (10.0, -1.0e20),
            (f64::from(i32::MAX) + 1.0, 10.0),
            (10.0, f64::from(i32::MIN) - 1.0),
        ];
        for (x, y) in cases {
            let mut hit: *mut c_void = ptr::null_mut();
            // SAFETY: fragment_root is live and hit is a valid out pointer; the provider must
            // answer with the root fallback for these invalid coordinates.
            assert_eq!(
                unsafe { (root_vtbl.ElementProviderFromPoint)(fragment_root, x, y, &mut hit) },
                S_OK,
                "case ({x}, {y})"
            );
            assert!(!hit.is_null(), "case ({x}, {y})");
            assert_eq!(read_name(hit), "UIA point test", "case ({x}, {y})");
            assert_eq!(release(hit), 0, "case ({x}, {y})");
        }

        // A valid in-range point still resolves to the child node (no over-eager fallback).
        let mut point = POINT { x: 120, y: 20 };
        // SAFETY: the fixture window is live and point is a valid in/out POINT.
        assert!(unsafe { ClientToScreen(fixture.hwnd(), &mut point) }.as_bool());
        let mut hit: *mut c_void = ptr::null_mut();
        // SAFETY: fragment_root is live and hit is a valid out pointer.
        assert_eq!(
            unsafe {
                (root_vtbl.ElementProviderFromPoint)(
                    fragment_root,
                    f64::from(point.x),
                    f64::from(point.y),
                    &mut hit,
                )
            },
            S_OK
        );
        assert_eq!(read_name(hit), "Symbol");
        assert_eq!(release(hit), 0);

        assert_eq!(release(fragment_root), 1);
        assert_eq!(release(root), 0);
    }
}
