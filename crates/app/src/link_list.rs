//! Several links from one pasted text, fetched one after the other into one list of games.

use std::collections::VecDeque;

use luft_core::{GameTree, SkippedGames};

use crate::link_fetch::FetchedLink;
use crate::link_import::ChessLink;
use crate::text_search::{PastedItem, PastedList};

/// The games and positions of a [`PastedList`], filled in the order of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkList {
    waiting: VecDeque<PastedItem>,
    links: usize,
    links_left_out: usize,
    fetched: usize,
    positions: usize,
    games: Vec<GameTree>,
    skipped: Option<SkippedGames>,
    first_error: Option<String>,
}

impl LinkList {
    #[must_use]
    pub fn new(list: PastedList) -> Self {
        let is_link = |item: &&PastedItem| matches!(item, PastedItem::Link(_));
        Self {
            links: list.items.iter().filter(is_link).count(),
            links_left_out: list.links_left_out,
            waiting: list.items.into(),
            fetched: 0,
            positions: 0,
            games: Vec::new(),
            skipped: None,
            first_error: None,
        }
    }

    /// The link to fetch now, or `None` when the list is complete.
    pub fn next_link(&mut self) -> Option<ChessLink> {
        while let Some(item) = self.waiting.pop_front() {
            match item {
                PastedItem::Link(link) => return Some(link),
                PastedItem::Position(position) => {
                    self.positions += 1;
                    self.games.push(position.tree);
                }
            }
        }
        None
    }

    /// `message` about the link that is being fetched, with its place among the links.
    #[must_use]
    pub fn progress(&self, message: &str) -> String {
        let is_link = |item: &&PastedItem| matches!(item, PastedItem::Link(_));
        let current = self.links - self.waiting.iter().filter(is_link).count();
        format!("Link {current} of {}: {message}", self.links)
    }

    /// Add what the current link has brought: of a study chapter only this chapter.
    pub fn add(&mut self, fetched: FetchedLink) {
        self.fetched += 1;
        if let ChessLink::LichessStudy {
            chapter_id: Some(_),
            ..
        } = fetched.link
        {
            let mut games = fetched.games.into_iter();
            self.games.extend(games.nth(fetched.initial_game_index));
            return;
        }
        self.games.extend(fetched.games);
        match (&mut self.skipped, fetched.skipped) {
            (Some(skipped), Some(more)) => skipped.count += more.count,
            (None, more) => self.skipped = more,
            (Some(_), None) => {}
        }
    }

    /// Go on without the current link. If the site itself does not answer, the other links would
    /// only fail as well, so they are dropped.
    pub fn fail(&mut self, error: String, site_unavailable: bool) {
        self.first_error.get_or_insert(error);
        if site_unavailable {
            self.waiting
                .retain(|item| matches!(item, PastedItem::Position(_)));
        }
    }

    /// The complete list, what it holds, and what is missing in it.
    #[must_use]
    pub fn finish(self) -> (Vec<GameTree>, String, Option<String>, Option<SkippedGames>) {
        let counted = |count: usize, noun: &str| {
            let plural = if count == 1 { "" } else { "s" };
            format!("{count} {noun}{plural}")
        };
        let mut contents = Vec::new();
        if self.fetched > 0 {
            let games = counted(self.games.len() - self.positions, "game");
            contents.push(format!("{games} from {}", counted(self.fetched, "link")));
        }
        if self.positions > 0 {
            contents.push(counted(self.positions, "position"));
        }
        let mut missing = Vec::new();
        if let Some(error) = self.first_error {
            let failed = self.links - self.fetched;
            missing.push(format!("{failed} of {} links failed: {error}", self.links));
        }
        if self.links_left_out > 0 {
            let all = self.links + self.links_left_out;
            missing.push(format!("only the first {} of {all} links", self.links));
        }
        let missing = (!missing.is_empty()).then(|| missing.join("; "));
        (self.games, contents.join(" and "), missing, self.skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(id: &str) -> ChessLink {
        ChessLink::LichessGame { id: id.to_owned() }
    }

    fn fetched(id: &str, unreadable: usize) -> FetchedLink {
        let damaged = "[White \"X\"]\n\n1. Ke3 *\n\n".repeat(unreadable);
        let pgn = format!("{damaged}[White \"A\"]\n\n1. e4 *");
        let parsed = luft_core::parse_pgn_bytes(pgn.as_bytes()).expect("games");
        FetchedLink {
            link: link(id),
            games: parsed.games,
            skipped: parsed.skipped,
            initial_game_index: 0,
            initial_node: None,
        }
    }

    #[test]
    fn counts_what_was_loaded_and_what_is_missing() {
        let items = ["a", "b", "c"].map(|id| PastedItem::Link(link(id)));
        let list = PastedList {
            items: items.into(),
            links_left_out: 2,
        };
        let mut list = LinkList::new(list);
        assert_eq!(list.next_link(), Some(link("a")));
        assert_eq!(list.progress("..."), "Link 1 of 3: ...");
        list.add(fetched("a", 1));
        assert_eq!(list.next_link(), Some(link("b")));
        list.add(fetched("b", 2));
        assert_eq!(list.next_link(), Some(link("c")));
        assert_eq!(list.progress("..."), "Link 3 of 3: ...");
        list.fail("Gone".to_owned(), false);
        assert_eq!(list.next_link(), None);

        let (games, contents, missing, skipped) = list.finish();
        assert_eq!(games.len(), 2);
        assert_eq!(contents, "2 games from 2 links");
        assert_eq!(
            missing.as_deref(),
            Some("1 of 3 links failed: Gone; only the first 3 of 5 links")
        );
        assert_eq!(skipped.map(|skipped| skipped.count), Some(3));
    }
}
