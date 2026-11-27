use crate::widgets::virtual_list::px;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Block {
    pub(super) fixed: f32,
    pub(super) ask: f32,
}

fn fair(room: f32, asks: &[f32]) -> Vec<f32> {
    let mut order: Vec<usize> = (0..asks.len()).collect();
    order.sort_by(|a, b| asks[*a].total_cmp(&asks[*b]));
    let mut out = vec![0.0; asks.len()];
    let mut left = room.max(0.0);
    for (done, ix) in order.iter().enumerate() {
        let others = px(asks.len() - done, 1.0);
        let give = asks[*ix].min(left / others);
        out[*ix] = give;
        left -= give;
    }
    out
}

pub(super) fn lists(room: f32, gap: f32, blocks: &[Block], main: Option<(usize, f32)>) -> Vec<f32> {
    let gaps = px(blocks.len().saturating_sub(1), gap);
    let fixed: f32 = blocks.iter().map(|b| b.fixed).sum();
    let left = (room - fixed - gaps).max(0.0);
    let mut asks: Vec<f32> = blocks.iter().map(|b| b.ask).collect();
    let Some((ix, floor)) = main else {
        return fair(left, &asks);
    };
    let keep = asks[ix].min(floor);
    asks[ix] = 0.0;
    let mut out = fair(left - keep, &asks);
    out[ix] = left - out.iter().sum::<f32>();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(fixed: f32, ask: f32) -> Block {
        Block { fixed, ask }
    }

    #[test]
    fn short_lists_keep_their_height_and_long_ones_share_the_rest() {
        assert_eq!(fair(100.0, &[10.0, 20.0]), [10.0, 20.0]);
        assert_eq!(fair(100.0, &[500.0, 20.0]), [80.0, 20.0]);
        assert_eq!(fair(90.0, &[500.0, 500.0, 500.0]), [30.0, 30.0, 30.0]);
        assert_eq!(fair(100.0, &[]), Vec::<f32>::new());
        assert_eq!(fair(-5.0, &[10.0]), [0.0]);
    }

    #[test]
    fn the_tree_takes_what_the_short_lists_leave() {
        let blocks = [block(0.0, 100.0), block(30.0, 40.0), block(30.0, 96.0)];
        let got = lists(700.0, 4.0, &blocks, Some((0, 96.0)));
        assert_eq!(got, [496.0, 40.0, 96.0]);
        assert!((got.iter().sum::<f32>() + 60.0 + 8.0 - 700.0).abs() < 0.01);
    }

    #[test]
    fn a_long_list_takes_the_height_the_others_leave() {
        let blocks = [block(24.0, 0.0), block(30.0, 576.0)];
        let got = lists(300.0, 4.0, &blocks, Some((0, 96.0)));
        assert_eq!(got, [0.0, 242.0], "the heading and the gap come off first");
    }

    #[test]
    fn the_tree_keeps_its_floor_while_long_lists_take_the_rest() {
        let blocks = [block(0.0, 960.0), block(26.0, 144.0), block(26.0, 576.0)];
        let got = lists(700.0, 4.0, &blocks, Some((0, 96.0)));
        assert_eq!(got, [96.0, 144.0, 400.0]);
    }

    #[test]
    fn a_tree_shorter_than_its_floor_keeps_only_its_rows() {
        let blocks = [block(0.0, 48.0), block(26.0, 576.0)];
        let got = lists(700.0, 4.0, &blocks, Some((0, 96.0)));
        assert_eq!(got, [94.0, 576.0]);
    }

    #[test]
    fn with_no_main_block_every_list_shares_fairly_and_no_room_gives_nothing() {
        let got = lists(130.0, 4.0, &[block(30.0, 100.0), block(30.0, 100.0)], None);
        assert_eq!(got, [33.0, 33.0]);
        assert_eq!(lists(10.0, 4.0, &[block(30.0, 100.0)], None), [0.0]);
    }
}
