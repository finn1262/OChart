//! UI Automation app wiring tests: semantics -> UiaTree projection (roles, names, values,
//! descriptions, physical bounds, states, actions), action dispatch (Invoke, Toggle, Select on
//! tabs/list items, SetValue, Focus) and stale/unsupported request rejection.

mod common;

use std::time::Duration;

use common::mocks::RecordingNotifier;
use common::{TestApp, TestRoot, no_live_venues};
use ochart::commands::{CMD_ALERTS, CMD_SETTINGS};
use ochart::ids;
use ochart::state::{AppOptions, Dialog};
use ochart_platform::uia::{UiaAction, UiaActionRequest, UiaNode, UiaRole, UiaTree};
use ochart_ui::Role;

fn launch(root: &TestRoot) -> TestApp {
    let notifier = RecordingNotifier::new();
    let app = ochart::app::App::open(no_live_venues(
        AppOptions::headless(root.path())
            .with_demo_bars(40)
            .with_notifier(Box::new(notifier)),
    ))
    .expect("open app");
    let mut t = TestApp::from_app(app, 1440, 900, 1.0);
    t.wait_ready();
    t.frame();
    t
}

fn dispatch(t: &mut TestApp, request: UiaActionRequest) -> bool {
    let accepted = t.app.dispatch_uia_request(request);
    t.frame();
    accepted
}

#[test]
fn projection_maps_shell_semantics_to_a_valid_uia_tree() {
    let root = TestRoot::new();
    let mut t = launch(&root);
    let output = t.output();
    let tree = t.app.uia_tree().expect("projected tree").clone();
    tree.validate().expect("valid UiaTree");
    let root_node = tree.root().expect("root node");
    assert_eq!(root_node.role, UiaRole::Window);
    let semantics_root = output.semantics_root().expect("semantics root");
    assert_eq!(
        semantics_root.node_count(),
        tree.nodes.len(),
        "one UiaNode per semantics node"
    );

    // Buttons: name, role, Invoke action, stable id = Id::raw(), physical bounds.
    let settings = tree
        .node(ids::top_settings().raw())
        .expect("settings button node");
    assert_eq!(settings.role, UiaRole::Button);
    assert_eq!(settings.name, "Settings");
    assert!(settings.enabled);
    assert!(settings.actions.contains(&UiaAction::Invoke));
    assert!(settings.bounds.width > 0.0 && settings.bounds.height > 0.0);
    assert!(settings.bounds.x >= 0.0 && settings.bounds.y >= 0.0);
    assert!(settings.bounds.x + settings.bounds.width <= 1440.0 + 1.0);
    assert!(settings.bounds.y + settings.bounds.height <= 900.0 + 1.0);
    let semantics_settings = output.find(ids::top_settings()).expect("semantics node");
    assert_eq!(settings.bounds.x, semantics_settings.bounds.x);
    assert_eq!(settings.bounds.y, semantics_settings.bounds.y);
    assert_eq!(settings.bounds.width, semantics_settings.bounds.w);
    assert_eq!(settings.bounds.height, semantics_settings.bounds.h);
    // Descriptions are projected: a splitter carries the toolkit's resize help text.
    let splitter = tree
        .nodes
        .iter()
        .find(|node| node.role == UiaRole::Splitter)
        .expect("splitter node projected");
    let description = splitter
        .description
        .as_deref()
        .expect("splitter description projected");
    assert!(
        description.starts_with("Drag or use arrow keys to resize"),
        "{description}"
    );
    let mut semantics_description = None;
    output.semantics_root().expect("root").visit(&mut |node| {
        if node.id.raw() == splitter.id {
            semantics_description = node.description.clone();
        }
    });
    assert_eq!(semantics_description.as_deref(), Some(description));
    assert_eq!(settings.description, semantics_settings.description);

    // Single ticker button: role, name (venue and symbol), Invoke action, focusable.
    let ticker = tree.node(ids::top_ticker().raw()).expect("ticker button");
    assert_eq!(ticker.role, UiaRole::Button);
    assert_eq!(ticker.name, "DEMO: BTCUSD");
    assert!(ticker.actions.contains(&UiaAction::Invoke));
    assert!(ticker.focusable);

    // Watchlist list with ListItem children exposing Select.
    let list = tree.node(ids::wl_list().raw()).expect("watchlist list");
    assert_eq!(list.role, UiaRole::List);
    let rows: Vec<&UiaNode> = tree.children(list.id).collect();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|row| row.role == UiaRole::ListItem));
    assert!(rows.iter().any(|row| row.name.contains("BTCUSD")));
    let btc_row = rows.iter().find(|row| row.name.contains("BTCUSD")).unwrap();
    assert!(btc_row.actions.contains(&UiaAction::Select));
    assert_eq!(
        btc_row.selected,
        Some(true),
        "active pane symbol row is selected"
    );
    let eth_row = rows.iter().find(|row| row.name.contains("ETHUSD")).unwrap();
    assert_eq!(eth_row.selected, Some(false));

    // The timeframe picker is a button opening the grouped interval menu; its name carries
    // the active display code. Checkboxes expose checked state + Toggle action.
    let timeframe = tree
        .node(ids::top_timeframe().raw())
        .expect("timeframe button");
    assert_eq!(timeframe.role, UiaRole::Button);
    assert!(timeframe.name.contains("1m"));

    t.app.run_command(CMD_SETTINGS);
    t.frame();
    let dialog_tree = t.app.uia_tree().expect("dialog tree").clone();
    dialog_tree.validate().expect("valid dialog tree");
    assert!(
        dialog_tree
            .nodes
            .iter()
            .any(|node| node.role == UiaRole::Dialog && node.name == "Settings")
    );
    let magnet = dialog_tree
        .node(ids::settings_magnet().raw())
        .expect("magnet toggle");
    assert_eq!(magnet.role, UiaRole::CheckBox);
    assert_eq!(magnet.checked, Some(false));
    assert!(magnet.actions.contains(&UiaAction::Toggle));
    assert!(magnet.focusable);
    // take_uia_update hands the tree to the bridge only when it changed.
    let first = t.app.take_uia_update();
    assert!(first.is_some());
    assert!(
        t.app.take_uia_update().is_none(),
        "unchanged tree is not pushed again"
    );
    t.frame();
    assert!(
        t.app.take_uia_update().is_none(),
        "rendering without changes keeps the same tree"
    );
    // Disabled buttons keep their advertised actions in the projection.
    t.click_id(ids::settings_done());
    t.frame();
    let tree = t.app.uia_tree().expect("tree").clone();
    let delete = tree
        .node(ids::rail_delete().raw())
        .expect("delete drawing button");
    assert!(!delete.enabled, "disabled while no drawing is selected");
    assert!(delete.actions.contains(&UiaAction::Invoke));
}

#[test]
fn invoke_runs_the_same_handlers_as_button_clicks() {
    let root = TestRoot::new();
    let mut t = launch(&root);
    assert_eq!(t.app.dialog(), None);

    // Invoke the Settings icon button through UIA -> opens the modal.
    let accepted = dispatch(
        &mut t,
        UiaActionRequest::new(ids::top_settings().raw(), UiaAction::Invoke),
    );
    assert!(accepted);
    assert_eq!(t.app.dialog(), Some(Dialog::Settings));
    let tree = t.app.uia_tree().expect("tree").clone();
    assert!(
        tree.nodes
            .iter()
            .any(|node| node.role == UiaRole::Dialog && node.name == "Settings")
    );

    // Invoke the dialog's Done button -> closes it.
    let accepted = dispatch(
        &mut t,
        UiaActionRequest::new(ids::settings_done().raw(), UiaAction::Invoke),
    );
    assert!(accepted);
    assert_eq!(t.app.dialog(), None);

    // Invoke opens the alerts dialog; invoke "New rule" opens the editor.
    let tree = t.app.uia_tree().expect("tree").clone();
    let alerts_button = tree.node(ids::top_alerts().raw()).expect("alerts button");
    assert!(alerts_button.actions.contains(&UiaAction::Invoke));
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(alerts_button.id, UiaAction::Invoke)
    ));
    assert_eq!(t.app.dialog(), Some(Dialog::Alerts));
    let tree = t.app.uia_tree().expect("tree").clone();
    let new_rule = tree.node(ids::alerts_new().raw()).expect("new rule button");
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(new_rule.id, UiaAction::Invoke)
    ));
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));

    // Disabled buttons reject Invoke (UIA reports not enabled; nothing happens).
    t.app.close_dialog();
    t.frame();
    let tree = t.app.uia_tree().expect("tree").clone();
    let delete = tree.node(ids::rail_delete().raw()).expect("delete button");
    assert!(!delete.enabled);
    assert!(!dispatch(
        &mut t,
        UiaActionRequest::new(delete.id, UiaAction::Invoke)
    ));
}

#[test]
fn set_value_and_toggle_update_inputs_and_switches() {
    let root = TestRoot::new();
    let mut t = launch(&root);
    // Invoke on the ticker button opens symbol search; SetValue on its text input updates
    // the popup query and UIA value.
    let ticker = t
        .app
        .uia_tree()
        .expect("tree")
        .node(ids::top_ticker().raw())
        .expect("ticker")
        .clone();
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(ticker.id, UiaAction::Invoke)
    ));
    assert!(t.app.symbol_search_open());
    assert_eq!(t.app.focused_widget(), Some(ids::symbol_search_input()));
    assert!(dispatch(
        &mut t,
        UiaActionRequest::set_value(ids::symbol_search_input().raw(), "eth"),
    ));
    assert_eq!(t.app.symbol_search_query(), "eth");
    let tree = t.app.uia_tree().expect("tree").clone();
    let search = tree
        .node(ids::symbol_search_input().raw())
        .expect("symbol search input");
    assert_eq!(search.value.as_deref(), Some("eth"));

    // SetValue on the alert editor level draft, then Invoke Save uses it.
    t.app.run_command(CMD_ALERTS);
    t.frame();
    let tree = t.app.uia_tree().expect("tree").clone();
    let new_rule = tree.node(ids::alerts_new().raw()).expect("new rule");
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(new_rule.id, UiaAction::Invoke)
    ));
    assert_eq!(t.app.dialog(), Some(Dialog::AlertEditor));
    assert!(dispatch(
        &mut t,
        UiaActionRequest::set_value(ids::alert_editor_level().raw(), "43210.5"),
    ));
    assert_eq!(t.app.alert_editor().unwrap().level_text, "43210.5");
    let tree = t.app.uia_tree().expect("tree").clone();
    let save = tree
        .node(ids::alert_editor_save().raw())
        .expect("save button");
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(save.id, UiaAction::Invoke)
    ));
    assert_eq!(t.app.alert_rules().len(), 1);
    assert_eq!(t.app.alert_rules()[0].level, 43210.5);
    t.app.close_dialog();
    t.frame();

    // Toggle flips switches through the same handlers (Settings dialog).
    t.app.run_command(CMD_SETTINGS);
    t.frame();
    let magnet_id = ids::settings_magnet().raw();
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(magnet_id, UiaAction::Toggle)
    ));
    assert!(t.app.settings().magnet);
    let tree = t.app.uia_tree().expect("tree").clone();
    assert_eq!(tree.node(magnet_id).unwrap().checked, Some(true));
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(magnet_id, UiaAction::Toggle)
    ));
    assert!(!t.app.settings().magnet);
    let tree = t.app.uia_tree().expect("tree").clone();
    assert_eq!(tree.node(magnet_id).unwrap().checked, Some(false));
    // Sound switch (default off) can be toggled through UIA too.
    let sound_id = ids::settings_sound().raw();
    assert!(!t.app.settings().sound);
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(sound_id, UiaAction::Toggle)
    ));
    assert!(t.app.settings().sound);
    // Read-only / non-value nodes reject SetValue.
    let tree = t.app.uia_tree().expect("tree").clone();
    let label = tree
        .nodes
        .iter()
        .find(|node| node.role == UiaRole::Text && !node.name.is_empty())
        .expect("a text label");
    assert!(!dispatch(
        &mut t,
        UiaActionRequest::set_value(label.id, "x")
    ));
}

#[test]
fn select_switches_tabs_and_watchlist_rows() {
    let root = TestRoot::new();
    let mut t = launch(&root);
    // Alerts dialog tabs.
    t.app.run_command(CMD_ALERTS);
    t.frame();
    let tree = t.app.uia_tree().expect("tree").clone();
    let tab_list = tree.node(ids::alerts_tabs().raw()).expect("tab list");
    assert_eq!(tab_list.role, UiaRole::TabList);
    let tabs: Vec<&UiaNode> = tree.children(tab_list.id).collect();
    let names: Vec<&str> = tabs.iter().map(|tab| tab.name.as_str()).collect();
    assert_eq!(names, vec!["Rules", "History", "Notifications"]);
    assert_eq!(tabs[0].role, UiaRole::Tab);
    assert_eq!(tabs[0].selected, Some(true));
    assert!(tabs[1].actions.contains(&UiaAction::Select));
    let history_tab = tabs[1].clone();
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(history_tab.id, UiaAction::Select)
    ));
    assert_eq!(t.app.alert_tab(), 1);
    let tree = t.app.uia_tree().expect("tree").clone();
    let tabs: Vec<&UiaNode> = tree.children(tab_list.id).collect();
    assert_eq!(tabs[0].selected, Some(false));
    assert_eq!(tabs[1].selected, Some(true));
    assert!(t.output().find(ids::alerts_history_tab()).is_some());
    // Selecting the Notifications tab opens the notification center (and marks entries read).
    let notifications_tab = tabs[2].clone();
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(notifications_tab.id, UiaAction::Select)
    ));
    assert_eq!(t.app.alert_tab(), 2);
    assert!(t.output().find(ids::notifications_list()).is_some());
    t.app.close_dialog();
    t.frame();

    // Watchlist list item -> selects the symbol in the active pane.
    let tree = t.app.uia_tree().expect("tree").clone();
    let eth_row = tree
        .children(ids::wl_list().raw())
        .find(|row| row.name.contains("ETHUSD"))
        .expect("ETHUSD row")
        .clone();
    assert_eq!(eth_row.role, UiaRole::ListItem);
    assert!(eth_row.actions.contains(&UiaAction::Select));
    assert!(dispatch(
        &mut t,
        UiaActionRequest::new(eth_row.id, UiaAction::Select)
    ));
    assert_eq!(t.app.pane_symbol(0), Some("ETHUSD"));
    t.wait_until(Duration::from_secs(10), |app| {
        app.app
            .pane_load_state(0)
            .is_some_and(|state| *state == ochart::state::PaneLoadState::Loaded)
            && app.app.is_ready()
    });
    let tree = t.app.uia_tree().expect("tree").clone();
    let eth_row = tree
        .children(ids::wl_list().raw())
        .find(|row| row.name.contains("ETHUSD"))
        .expect("ETHUSD row")
        .clone();
    assert_eq!(eth_row.selected, Some(true));
}

#[test]
fn focus_moves_keyboard_focus_and_invalid_requests_are_rejected() {
    let root = TestRoot::new();
    let mut t = launch(&root);
    assert_eq!(t.app.focused_widget(), None);

    // Focus the Settings button: the frame loop traverses focus with Tab until it lands there.
    let accepted = t
        .app
        .dispatch_uia_request(UiaActionRequest::focus(ids::top_settings().raw()));
    assert!(accepted);
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::top_settings()));
    let focused_id = ids::top_settings().raw();
    assert_eq!(t.app.uia_tree().unwrap().focused, Some(focused_id));
    assert!(t.app.uia_tree().unwrap().node(focused_id).unwrap().focused);

    // Focus a widget inside a modal dialog (focus trap keeps focus inside the modal).
    t.app.run_command(CMD_SETTINGS);
    t.frame();
    let accepted = t
        .app
        .dispatch_uia_request(UiaActionRequest::focus(ids::settings_sound().raw()));
    assert!(accepted);
    t.frame();
    assert_eq!(t.app.focused_widget(), Some(ids::settings_sound()));
    t.app.close_dialog();
    t.frame();

    // Stale ids, non-focusable and disabled nodes are rejected without side effects.
    let tree = t.app.uia_tree().expect("tree").clone();
    assert!(
        !t.app
            .dispatch_uia_request(UiaActionRequest::new(0xDEAD_BEEF, UiaAction::Invoke))
    );
    let label = tree
        .nodes
        .iter()
        .find(|node| node.role == UiaRole::Text && !node.focusable)
        .expect("non-focusable label");
    assert!(
        !t.app
            .dispatch_uia_request(UiaActionRequest::focus(label.id))
    );
    let disabled = tree
        .node(ids::rail_delete().raw())
        .expect("disabled delete");
    assert!(
        !t.app
            .dispatch_uia_request(UiaActionRequest::focus(disabled.id))
    );
    assert!(
        !t.app
            .dispatch_uia_request(UiaActionRequest::new(disabled.id, UiaAction::Toggle))
    );
    let button_without_toggle = tree.node(ids::top_settings().raw()).unwrap();
    assert!(!t.app.dispatch_uia_request(UiaActionRequest::new(
        button_without_toggle.id,
        UiaAction::Toggle
    )));
    // A non-modal tree projection still validates after closing dialogs (focus was restored).
    t.frame();
    t.app
        .uia_tree()
        .expect("tree")
        .validate()
        .expect("valid tree");
    let semantics_roles = t.output().semantics_root().unwrap().node_count();
    assert_eq!(t.app.uia_tree().unwrap().nodes.len(), semantics_roles);
    let semantics = t.output().semantics_root().unwrap().clone();
    let mut checked_pairs = 0usize;
    fn walk(node: &ochart_ui::SemanticsNode, tree: &UiaTree, pairs: &mut usize) {
        if let Some(projected) = tree.node(node.id.raw()) {
            let expected = match node.role {
                Role::CheckBox | Role::RadioButton => {
                    Some(node.state.contains(ochart_ui::StateFlags::CHECKED))
                }
                _ => None,
            };
            if node.role == Role::CheckBox && !node.state.contains(ochart_ui::StateFlags::MIXED) {
                assert_eq!(projected.checked, expected);
                *pairs += 1;
            }
            assert_eq!(
                projected.selected,
                Some(node.state.contains(ochart_ui::StateFlags::SELECTED))
            );
            assert_eq!(
                projected.enabled,
                !node.state.contains(ochart_ui::StateFlags::DISABLED)
            );
            assert_eq!(
                projected.focusable,
                node.state.contains(ochart_ui::StateFlags::FOCUSABLE)
            );
            assert_eq!(projected.name, node.name);
            assert_eq!(projected.value, node.value);
            assert_eq!(projected.description, node.description);
        }
        for child in &node.children {
            walk(child, tree, pairs);
        }
    }
    walk(&semantics, t.app.uia_tree().unwrap(), &mut checked_pairs);
    assert!(
        checked_pairs > 0,
        "at least one checkbox/radio was compared"
    );
}

#[test]
fn realized_item_index_matches_child_ids_beyond_five_thousand_with_a_cap() {
    let parent = ids::wl_list();
    for index in [0usize, 7, 42, 999, 5001, 12_345] {
        let child = parent.child(&format!("item#{index}"));
        assert_eq!(
            ochart::uia_app::realized_item_index(parent, child.raw(), index + 1),
            Some(index)
        );
    }
    assert_eq!(
        ochart::uia_app::realized_item_index(parent, parent.child("other").raw(), 50),
        None
    );
    assert_eq!(
        ochart::uia_app::realized_item_index(parent, parent.child("item#9").raw(), 9),
        None,
        "max_items is an exclusive upper bound"
    );
    assert_eq!(
        ochart::uia_app::realized_item_index(parent, parent.child("item#12345").raw(), 12_345),
        None,
        "row at the cap is not scanned"
    );
}
