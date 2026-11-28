use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Gen<T> {
    value: Option<Arc<T>>,
    generation: u64,
}

impl<T> Default for Gen<T> {
    fn default() -> Self {
        Self {
            value: None,
            generation: 0,
        }
    }
}

impl<T> Gen<T> {
    pub(crate) fn offer(&mut self, generation: u64, latest: u64, value: Arc<T>) -> bool {
        if generation < latest || generation < self.generation {
            return false;
        }
        self.generation = generation;
        self.value = Some(value);
        true
    }

    pub(crate) fn offer_newer(&mut self, generation: u64, value: Arc<T>) -> bool {
        if self.value.is_some() && generation < self.generation {
            return false;
        }
        self.generation = generation;
        self.value = Some(value);
        true
    }

    #[cfg(test)]
    pub(crate) fn confirm(&mut self, generation: u64) {
        if self.value.is_some() && generation > self.generation {
            self.generation = generation;
        }
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn live(&self, latest: u64) -> Option<&Arc<T>> {
        self.value.as_ref().filter(|_| self.generation == latest)
    }

    pub(crate) fn get(&self) -> Option<&Arc<T>> {
        self.value.as_ref()
    }

    pub(crate) fn clear(&mut self) {
        self.value = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_generation_results_are_ignored() {
        let mut g: Gen<&str> = Gen::default();
        assert!(g.offer(2, 2, Arc::new("two")));
        assert!(!g.offer(1, 2, Arc::new("one")));
        assert_eq!(**g.get().unwrap(), "two");
        assert!(!g.offer(2, 3, Arc::new("late")));
        assert!(g.offer(3, 3, Arc::new("three")));
        assert_eq!(**g.get().unwrap(), "three");
        g.clear();
        assert!(g.get().is_none());
    }

    #[test]
    fn an_overtaken_result_beats_an_older_one_and_a_check_confirms_it() {
        let mut g: Gen<&str> = Gen::default();
        assert!(g.offer_newer(1, Arc::new("one")));
        assert!(g.offer_newer(3, Arc::new("three")));
        assert!(!g.offer_newer(2, Arc::new("two")), "older than shown");
        assert!(g.live(4).is_none());
        g.confirm(4);
        assert_eq!(g.live(4).map(|v| **v), Some("three"));
        g.confirm(2);
        assert_eq!(g.generation(), 4, "never goes back");
        g.clear();
        g.confirm(9);
        assert_eq!(g.generation(), 4, "nothing to confirm");
        assert!(g.offer_newer(1, Arc::new("after clear")));
    }
}
