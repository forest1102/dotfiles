use crate::common::*;

#[test]
fn the_default_layout_puts_the_sidebar_and_bar_frame_around_every_tab() {
    let world = World::new();

    let text = world.run(&["layout", "--default"]).text();

    let layout = Layout::parse(&text).expect("Zellij must be able to read it");
    for template in ["default_tab_template", "new_tab_template"] {
        assert_eq!(layout.section(template).unwrap_or_else(|| panic!("{template} is missing")).plugins(), sidebar_frame(), "{template}");
    }
    assert!(
        layout.section("default_tab_template").unwrap().has("children"),
        "the first tab's content goes where the template says `children`"
    );
    assert!(layout.has("tab"), "and the session starts with one tab");
}
