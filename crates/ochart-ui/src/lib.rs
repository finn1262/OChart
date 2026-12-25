//! OChart's own UI toolkit: declarative element builder, logical layout, themes, focus, input
//! routing, shortcuts, command palette, overlays, semantics tree and display-list output.
//!
//! See `docs/ui-toolkit.md` for the architecture, usage example and API reference.

#![forbid(unsafe_code)]
// Layout, routing and paint helpers take explicit geometry, theme and text arguments rather than
// hidden context structs, and the wide nested `if let` guards read clearer than let-chains.
#![allow(clippy::collapsible_if, clippy::too_many_arguments)]

pub mod action;
mod builder;
pub mod command;
pub mod geom;
pub mod id;
mod options;
mod paint;
pub mod painter;
mod routing;
pub mod semantics;
mod state;
pub mod text_bridge;
mod text_util;
pub mod theme;
mod tree;
mod ui;

pub use action::UiAction;
pub use builder::UiFrame;
pub use command::{CommandRegistry, CommandSpec, Shortcut, ShortcutError};
pub use geom::{Insets, LRect};
pub use id::{Id, id};
pub use options::{
    DropdownOptions, EmptyStateOptions, MenuItemOptions, ModalOptions, NumericInputOptions,
    SliderOptions, TextInputOptions, ToastOptions, VirtualListConfig,
};
pub use painter::{BuiltinIcon, Painter};
pub use semantics::{Role, SemanticsAction, SemanticsNode, StateFlags};
pub use theme::{StatusKind, Theme, ThemeKind, TypeToken};
pub use tree::FrameStyle;
pub use ui::{FrameInput, Ui, UiOutput};
