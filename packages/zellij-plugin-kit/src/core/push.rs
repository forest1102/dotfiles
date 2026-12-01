use std::collections::BTreeSet;

use anodized::spec;

/// 最後に配った内容と、配った先。変わったときは全員に、新しく現れた宛先にだけは現在の内容を送る。
#[derive(Debug, Default)]
pub struct Pushed {
    json: String,
    to: BTreeSet<u32>,
}

impl Pushed {
    #[spec(ensures: |ref to| to.windows(2).all(|pair| pair[0] < pair[1]))]
    pub fn plan(&mut self, json: &str, targets: impl IntoIterator<Item = u32>) -> Vec<u32> {
        let targets: BTreeSet<u32> = targets.into_iter().collect();
        let to = if json != self.json { targets.clone() } else { targets.difference(&self.to).copied().collect() };
        self.json = json.to_string();
        self.to = targets;
        to.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_goes_to_everyone_and_the_same_content_only_to_newcomers() {
        let mut pushed = Pushed::default();
        assert_eq!(pushed.plan("a", [3, 1]), [1, 3]);
        assert!(pushed.plan("a", [1, 3]).is_empty());
        assert_eq!(pushed.plan("a", [1, 3, 7]), [7]);
        assert_eq!(pushed.plan("b", [1, 7]), [1, 7]);
        // いったん消えた宛先が戻ってきたら、新しい宛先として送り直す
        assert!(pushed.plan("b", []).is_empty());
        assert_eq!(pushed.plan("b", [1]), [1]);
        assert_eq!(pushed.plan("b", [1, 1, 2]), [2], "a duplicated target is listed once");
    }
}
