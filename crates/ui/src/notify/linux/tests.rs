use super::{escape_markup, popups_off};

#[test]
fn popups_turned_off_for_monochrome_in_plasma_mean_denied() {
    let rc = "[Applications][slack]\nSeen=true\n\n[Applications][monochrome]\nSeen=true\nShowPopups=false\n";
    assert!(popups_off(rc));
}

#[test]
fn popups_off_for_another_app_leave_monochrome_allowed() {
    let rc = "[Applications][slack]\nShowPopups=false\n\n[Applications][monochrome]\nSeen=true\n";
    assert!(!popups_off(rc), "only the monochrome section counts");
    assert!(!popups_off(""), "an app plasma never saw is allowed");
}

#[test]
fn agent_text_with_angle_brackets_reaches_the_banner_as_text() {
    assert_eq!(
        escape_markup("Vec<String> & <b>x</b>"),
        "Vec&lt;String&gt; &amp; &lt;b&gt;x&lt;/b&gt;"
    );
}
