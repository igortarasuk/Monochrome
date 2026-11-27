use iced::Element;

use crate::kit::input::select;
use crate::theme::Look;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choice<K> {
    pub(crate) key: K,
    pub(crate) label: String,
}

impl<K> std::fmt::Display for Choice<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub(crate) fn pick<'a, K, M>(
    l: Look,
    options: Vec<Choice<K>>,
    now: &K,
    width: f32,
    on: impl Fn(K) -> M + 'a,
) -> Element<'a, M>
where
    K: Clone + PartialEq + 'a,
    M: Clone + 'a,
{
    let chosen = options.iter().find(|c| &c.key == now).cloned();
    let shown = chosen
        .as_ref()
        .map_or_else(String::new, |c| c.label.clone());
    select(l, options, chosen, &shown, move |c: Choice<K>| on(c.key))
        .width(width)
        .into()
}
