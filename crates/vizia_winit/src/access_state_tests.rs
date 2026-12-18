use crate::access_state::AccessState;

#[test]
fn no_updates_before_the_first_tree() {
    let state = AccessState::default();
    assert!(!state.sends_updates());
}

#[test]
fn the_first_tree_turns_updates_on() {
    let mut state = AccessState::default();
    state.initial_tree_sent();
    assert!(state.sends_updates());
}

#[test]
fn deactivation_stops_updates_and_does_not_panic() {
    let mut state = AccessState::default();
    state.initial_tree_sent();
    state.deactivated();
    assert!(!state.sends_updates());
}

#[test]
fn deactivation_before_any_tree_is_harmless() {
    let mut state = AccessState::default();
    state.deactivated();
    assert!(!state.sends_updates());
}

#[test]
fn a_screen_reader_turned_on_again_gets_a_new_full_tree() {
    let mut state = AccessState::default();
    state.initial_tree_sent();
    state.deactivated();
    state.initial_tree_sent();
    assert!(state.sends_updates());
    state.deactivated();
    state.deactivated();
    assert!(!state.sends_updates());
}
