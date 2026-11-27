use super::*;

fn commit_at(fx: &Fixture, refname: &str, subject: &str) {
    let sha = fx.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", subject]);
    fx.git(&["update-ref", refname, &sha]);
}

#[test]
fn flow_the_log_shows_the_current_branch_and_follows_a_switch() {
    let mut f = Flow::start(|fx| {
        commit_at(fx, "refs/heads/side", "Side branch work");
        commit_at(fx, "refs/review/eng-1", "Review draft ENG-1");
    });
    f.press(Message::Run(Action::History));
    assert!(f.sees("Current branch"));
    assert!(
        !f.sees("Side branch work"),
        "another branch is not in the log"
    );
    f.fx.git(&["switch", "-q", "side"]);
    f.until("the side branch's log", |f| f.sees("Side branch work"));
    f.fx.git(&["switch", "-q", "-"]);
    f.until("back on the first branch", |f| !f.sees("Side branch work"));
    f.click("All branches");
    assert!(f.sees("Side branch work"));
    assert!(!f.sees("Review draft ENG-1"));
    f.click("All refs");
    assert_eq!(f.model().history.scope, mono_git::read::RefScope::All);
    assert!(f.sees("Review draft ENG-1"), "the chip reads every ref");
    f.click("Current branch");
    assert!(!f.sees("Review draft ENG-1") && !f.sees("Side branch work"));
    assert!(f.model().errors.is_empty(), "{:?}", f.model().errors);
}
