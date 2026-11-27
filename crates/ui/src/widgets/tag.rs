use iced::Element;
use mono_core::domain::{MergeRequest, MergeRequestState};

use crate::theme::{self, Look};

pub(crate) fn tag<'a, M: 'a>(
    l: Look,
    word: impl Into<String>,
    tone: u32,
    outlined: bool,
) -> Element<'a, M> {
    if outlined {
        crate::kit::chip::tag_ring(l, word, tone)
    } else {
        crate::kit::chip::tag_in(l, None, word, tone)
    }
}

pub(crate) fn tag_width(l: Look, word: &str) -> f32 {
    crate::kit::chip::tag_width(l, word, false)
}

pub(crate) fn mr_look(s: MergeRequestState) -> (&'static str, u32) {
    match s {
        MergeRequestState::Open => ("open", theme::MODIFIED),
        MergeRequestState::Approved => ("approved", theme::ADDED),
        MergeRequestState::Merged => ("merged", theme::TAG),
        MergeRequestState::Closed => ("closed", theme::REMOVED),
    }
}

pub(crate) fn mr_tag<'a, M: 'a>(l: Look, mr: &MergeRequest) -> Element<'a, M> {
    let (word, tone) = mr_look(mr.state);
    tag(l, format!("MR !{} {word}", mr.number), tone, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_shows_its_word() {
        let el: Element<'_, ()> = tag(Look::DEFAULT, "review", theme::MODIFIED, true);
        let mut ui = crate::testing::simulator(el);
        assert!(ui.find("review").is_ok());
    }

    #[test]
    fn a_merge_request_tag_names_its_number_and_state() {
        let mr = |state| MergeRequest {
            url: "https://forge.example.com/acme/x/-/merge_requests/12".into(),
            number: 12,
            state,
        };
        for (state, word, tone) in [
            (MergeRequestState::Open, "open", theme::MODIFIED),
            (MergeRequestState::Approved, "approved", theme::ADDED),
            (MergeRequestState::Merged, "merged", theme::TAG),
            (MergeRequestState::Closed, "closed", theme::REMOVED),
        ] {
            assert_eq!(mr_look(state), (word, tone));
            let el: Element<'_, ()> = mr_tag(Look::DEFAULT, &mr(state));
            let mut ui = crate::testing::simulator(el);
            assert!(ui.find(format!("MR !12 {word}")).is_ok(), "{word}");
        }
    }

    #[test]
    fn a_tag_is_as_wide_as_the_kits_tag() {
        let l = Look::DEFAULT;
        assert!(
            (tag_width(l, "merged") - crate::kit::chip::tag_width(l, "merged", false)).abs()
                < f32::EPSILON
        );
        let el: Element<'_, ()> = tag(l, "default", theme::TEXT_MUTED, false);
        assert!(crate::testing::simulator(el).find("default").is_ok());
    }
}
