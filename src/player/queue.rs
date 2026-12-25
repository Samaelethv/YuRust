//! Logique pure de la file d'attente (aucun audio, aucun réseau) : testable seule.

use crate::model::Track;

/// Au-delà de cette position (en secondes), `previous` revient au début du titre.
pub const RESTART_THRESHOLD_SECS: f64 = 3.0;

/// Ce que doit faire le lecteur après un appel à [`QueueLogic::previous`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviousAction {
    /// Rejouer le titre courant depuis le début.
    Restart,
    /// Jouer le titre d'index donné (déjà devenu le titre courant).
    Track(usize),
    /// Rien à jouer (file vide).
    Nothing,
}

/// Résultat de [`QueueLogic::play_next`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayNextOutcome {
    /// Inséré à cet index ; la lecture en cours n'est pas touchée.
    Inserted(usize),
    /// La file était vide : le titre est devenu le courant et doit être joué.
    StartsPlayback,
}

/// Résultat de [`QueueLogic::remove`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// Index invalide ou file vide : rien n'a changé.
    Invalid,
    /// Titre non courant retiré : la lecture continue sans interruption.
    Removed,
    /// Le titre courant a été retiré. `next_available` : le suivant a pris sa place
    /// (index inchangé) et doit être joué ; sinon la lecture doit s'arrêter.
    CurrentRemoved { next_available: bool },
}

/// Mode de répétition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeatMode {
    /// Pas de répétition : à la fin de la file, la radio automatique prend le relais.
    #[default]
    Off,
    /// Toute la file : après le dernier titre, on repart du premier.
    All,
    /// Le titre courant en boucle (« suivant » change quand même de titre).
    One,
}

impl RepeatMode {
    /// Mode suivant au clic sur le bouton : désactivé → toute la file → un titre → désactivé.
    pub fn cycle(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RepeatMode::Off => "off",
            RepeatMode::All => "all",
            RepeatMode::One => "one",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "all" => RepeatMode::All,
            "one" => RepeatMode::One,
            _ => RepeatMode::Off,
        }
    }
}

/// File d'attente : titres passés, courant et à venir, plus l'index courant.
#[derive(Clone, Debug, Default)]
pub struct QueueLogic {
    tracks: Vec<Track>,
    index: Option<usize>,
    repeat: RepeatMode,
    /// Lecture aléatoire : ordre d'origine (identifiants) pour le rétablir à la désactivation.
    shuffle_order: Option<Vec<String>>,
    /// Nombre de titres « Lire ensuite » placés juste après le courant : l'aléatoire,
    /// activé ou désactivé, ne les déplace pas.
    next_up: usize,
}

impl QueueLogic {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn index(&self) -> Option<usize> {
        self.index
    }

    pub fn current(&self) -> Option<&Track> {
        self.index.and_then(|i| self.tracks.get(i))
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle_order.is_some()
    }

    /// Active ou désactive la lecture aléatoire. Activée : les titres à venir sont mélangés
    /// (le titre courant ne bouge pas). Désactivée : les titres à venir reprennent l'ordre
    /// d'origine (les titres ajoutés entre-temps restent à la fin). Dans les deux cas, les
    /// titres « Lire ensuite » restent juste après le courant.
    pub fn set_shuffle(&mut self, on: bool) {
        if on == self.shuffle() {
            return;
        }
        if on {
            self.shuffle_order = Some(self.tracks.iter().map(|t| t.video_id.0.clone()).collect());
            self.shuffle_upcoming();
        } else if let Some(order) = self.shuffle_order.take() {
            let start = self.index.map_or(0, |i| i + 1 + self.next_up);
            let pos = |t: &Track| order.iter().position(|id| *id == t.video_id.0).unwrap_or(usize::MAX);
            if start < self.tracks.len() {
                self.tracks[start..].sort_by_key(pos);
            }
        }
    }

    fn shuffle_upcoming(&mut self) {
        let start = self.index.map_or(0, |i| i + 1 + self.next_up);
        if start + 1 < self.tracks.len() {
            let rest = self.tracks.split_off(start);
            self.tracks.extend(crate::ui::util::shuffled(rest));
        }
    }

    /// Remplace la file et se place sur `start` (borné au dernier titre).
    /// Renvoie le nouvel index, `None` si `tracks` est vide. En lecture aléatoire, le titre
    /// choisi passe en tête et les autres sont mélangés derrière lui.
    pub fn play_queue(&mut self, tracks: Vec<Track>, start: usize) -> Option<usize> {
        self.tracks = tracks;
        self.next_up = 0;
        self.index = if self.tracks.is_empty() {
            None
        } else {
            Some(start.min(self.tracks.len() - 1))
        };
        if self.shuffle_order.is_some() {
            self.shuffle_order = Some(self.tracks.iter().map(|t| t.video_id.0.clone()).collect());
            if let Some(i) = self.index {
                let first = self.tracks.remove(i);
                self.tracks.insert(0, first);
                self.index = Some(0);
                self.shuffle_upcoming();
            }
        }
        self.index
    }

    /// Ajoute un titre à la fin. Renvoie `true` si la file était vide : le titre
    /// ajouté est alors devenu le titre courant et doit être joué.
    pub fn enqueue(&mut self, track: Track) -> bool {
        let was_empty = self.tracks.is_empty();
        self.tracks.push(track);
        if was_empty {
            self.index = Some(0);
        }
        was_empty
    }

    /// Insère `track` juste après le titre courant, sans toucher au titre courant.
    /// File vide : le titre devient le courant (`PlayNextOutcome::StartsPlayback`).
    pub fn play_next(&mut self, track: Track) -> PlayNextOutcome {
        match self.index {
            None => {
                self.tracks.push(track);
                self.index = Some(self.tracks.len() - 1);
                PlayNextOutcome::StartsPlayback
            }
            Some(i) => {
                self.tracks.insert(i + 1, track);
                self.next_up += 1;
                PlayNextOutcome::Inserted(i + 1)
            }
        }
    }

    /// Retire le titre d'index `index`. L'index courant est ajusté ; retirer le titre
    /// courant fait passer au suivant (qui prend sa place), ou, s'il n'y en a pas,
    /// revient au précédent (la lecture s'arrête, voir [`RemoveOutcome::CurrentRemoved`]).
    pub fn remove(&mut self, index: usize) -> RemoveOutcome {
        let Some(cur) = self.index else { return RemoveOutcome::Invalid };
        if index >= self.tracks.len() {
            return RemoveOutcome::Invalid;
        }
        self.tracks.remove(index);
        if index >= cur && index <= cur + self.next_up {
            // Titre « Lire ensuite » retiré, ou devenu le courant.
            self.next_up = self.next_up.saturating_sub(1);
        }
        if index < cur {
            self.index = Some(cur - 1);
            RemoveOutcome::Removed
        } else if index > cur {
            RemoveOutcome::Removed
        } else if cur < self.tracks.len() {
            RemoveOutcome::CurrentRemoved { next_available: true }
        } else {
            self.index = self.tracks.len().checked_sub(1);
            RemoveOutcome::CurrentRemoved { next_available: false }
        }
    }

    /// Déplace le titre `from` à la position `to` (borné) ; le titre courant est suivi.
    /// Renvoie `false` si `from` est invalide.
    pub fn move_track(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tracks.len() {
            return false;
        }
        let to = to.min(self.tracks.len() - 1);
        if from == to {
            return true;
        }
        let t = self.tracks.remove(from);
        self.tracks.insert(to, t);
        if let Some(cur) = self.index {
            let was_next_up = from > cur && from <= cur + self.next_up;
            self.index = Some(if cur == from {
                to
            } else if from < cur && to >= cur {
                cur - 1
            } else if from > cur && to <= cur {
                cur + 1
            } else {
                cur
            });
            if cur == from {
                self.next_up = 0;
            } else {
                // Placé juste après le courant (ou parmi les « Lire ensuite ») : il en fait partie.
                let new_cur = self.index.unwrap_or(cur);
                let others = self.next_up - usize::from(was_next_up);
                let joins = to > new_cur && to <= new_cur + others.max(1);
                self.next_up = others + usize::from(joins);
            }
        }
        true
    }

    /// Supprime tous les titres après le titre courant. Renvoie le nombre retiré.
    pub fn clear_upcoming(&mut self) -> usize {
        let Some(cur) = self.index else { return 0 };
        let n = self.tracks.len() - (cur + 1);
        self.tracks.truncate(cur + 1);
        self.next_up = 0;
        n
    }

    /// Passe au titre suivant. À la fin de la file : retour au premier titre en
    /// « répéter tout », sinon `None` (et index inchangé).
    pub fn next(&mut self) -> Option<usize> {
        let next = self.index? + 1;
        if next < self.tracks.len() {
            self.index = Some(next);
            self.next_up = self.next_up.saturating_sub(1);
            Some(next)
        } else if self.repeat == RepeatMode::All {
            self.index = Some(0);
            self.next_up = 0;
            Some(0)
        } else {
            None
        }
    }

    /// Règle du bouton « précédent » : au-delà de 3 s (ou sur le premier titre)
    /// on recommence le titre courant, sinon on recule d'un titre.
    pub fn previous(&mut self, position_secs: f64) -> PreviousAction {
        match self.index {
            None => PreviousAction::Nothing,
            Some(i) if position_secs > RESTART_THRESHOLD_SECS || i == 0 => PreviousAction::Restart,
            Some(i) => {
                self.index = Some(i - 1);
                if self.next_up > 0 {
                    self.next_up += 1; // le titre quitté reste devant eux
                }
                PreviousAction::Track(i - 1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VideoId;

    fn t(id: &str) -> Track {
        Track { video_id: VideoId(id.into()), title: id.into(), ..Default::default() }
    }

    fn q(n: usize, start: usize) -> QueueLogic {
        let mut q = QueueLogic::new();
        q.play_queue((0..n).map(|i| t(&format!("t{i}"))).collect(), start);
        q
    }

    fn cur(q: &QueueLogic) -> &str {
        &q.current().unwrap().video_id.0
    }

    #[test]
    fn repeat_all_wraps_to_first_track() {
        let mut queue = q(3, 2);
        assert_eq!(queue.next(), None);
        queue.set_repeat(RepeatMode::All);
        assert_eq!(queue.next(), Some(0));
        assert_eq!(cur(&queue), "t0");
        queue.set_repeat(RepeatMode::One);
        assert_eq!(queue.next(), Some(1), "« suivant » change de titre même en répéter un");
        assert_eq!(RepeatMode::Off.cycle().cycle().cycle(), RepeatMode::Off);
        assert_eq!(RepeatMode::parse(RepeatMode::One.as_str()), RepeatMode::One);
    }

    #[test]
    fn shuffle_keeps_current_and_restores_order() {
        let mut queue = q(30, 4);
        queue.set_shuffle(true);
        assert!(queue.shuffle());
        assert_eq!(cur(&queue), "t4");
        assert_eq!(queue.len(), 30);
        let head: Vec<_> = queue.tracks()[..5].iter().map(|t| t.video_id.0.clone()).collect();
        assert_eq!(head, ["t0", "t1", "t2", "t3", "t4"], "titres passés et courant inchangés");
        queue.enqueue(t("new"));
        queue.set_shuffle(false);
        let ids: Vec<_> = queue.tracks().iter().map(|t| t.video_id.0.clone()).collect();
        let mut want: Vec<String> = (0..30).map(|i| format!("t{i}")).collect();
        want.push("new".into());
        assert_eq!(ids, want);
    }

    fn upcoming(q: &QueueLogic, n: usize) -> Vec<String> {
        let i = q.index().unwrap();
        q.tracks()[i + 1..i + 1 + n].iter().map(|t| t.video_id.0.clone()).collect()
    }

    #[test]
    fn play_next_survives_shuffle_on_and_off() {
        let mut queue = q(40, 4);
        queue.play_next(t("a"));
        queue.set_shuffle(true);
        assert_eq!(upcoming(&queue, 1), ["a"], "aléatoire activé après « Lire ensuite »");
        queue.play_next(t("b"));
        assert_eq!(upcoming(&queue, 2), ["b", "a"], "« Lire ensuite » pendant l'aléatoire");
        queue.set_shuffle(false);
        assert_eq!(upcoming(&queue, 3), ["b", "a", "t5"], "aléatoire désactivé");
        queue.next();
        queue.set_shuffle(true);
        assert_eq!((cur(&queue), upcoming(&queue, 1)), ("b", vec!["a".to_string()]));
        queue.next();
        assert_eq!((cur(&queue), queue.next_up), ("a", 0));
    }

    #[test]
    fn next_up_follows_remove_and_move() {
        let mut queue = q(20, 3);
        queue.play_next(t("a"));
        queue.play_next(t("b"));
        queue.remove(4); // « b »
        assert_eq!((queue.next_up, upcoming(&queue, 1)), (1, vec!["a".to_string()]));
        queue.move_track(10, 4); // « Placer juste après le titre en cours »
        assert_eq!(queue.next_up, 2);
        queue.move_track(4, 15);
        assert_eq!(queue.next_up, 1);
        queue.move_track(0, 3); // titre passé placé juste après le courant (qui recule)
        assert_eq!((cur(&queue), queue.next_up), ("t3", 2));
        assert_eq!(upcoming(&queue, 2), ["t0", "a"]);
        queue.clear_upcoming();
        assert_eq!(queue.next_up, 0);
    }

    #[test]
    fn shuffled_play_queue_starts_with_chosen_track() {
        let mut queue = QueueLogic::new();
        queue.set_shuffle(true);
        queue.play_queue((0..10).map(|i| t(&format!("t{i}"))).collect(), 7);
        assert_eq!(queue.index(), Some(0));
        assert_eq!(cur(&queue), "t7");
        assert_eq!(queue.len(), 10);
    }

    #[test]
    fn play_queue_sets_start_and_clamps() {
        let mut queue = QueueLogic::new();
        assert_eq!(queue.play_queue(vec![], 0), None);
        assert!(queue.current().is_none());
        assert_eq!(queue.play_queue(vec![t("a"), t("b"), t("c")], 1), Some(1));
        assert_eq!(cur(&queue), "b");
        assert_eq!(queue.play_queue(vec![t("a"), t("b")], 9), Some(1));
        assert_eq!(cur(&queue), "b");
    }

    #[test]
    fn play_queue_replaces_previous_content() {
        let mut queue = q(5, 3);
        queue.play_queue(vec![t("x")], 0);
        assert_eq!(queue.len(), 1);
        assert_eq!(cur(&queue), "x");
    }

    #[test]
    fn enqueue_on_empty_queue_starts_it() {
        let mut queue = QueueLogic::new();
        assert!(queue.enqueue(t("a")));
        assert_eq!(queue.index(), Some(0));
        assert!(!queue.enqueue(t("b")));
        assert_eq!(queue.index(), Some(0));
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn next_advances_then_stops_at_end() {
        let mut queue = q(3, 0);
        assert_eq!(queue.next(), Some(1));
        assert_eq!(queue.next(), Some(2));
        assert_eq!(queue.next(), None);
        assert_eq!(queue.index(), Some(2), "l'index ne bouge pas à la fin");
        assert_eq!(QueueLogic::new().next(), None);
    }

    #[test]
    fn enqueue_after_end_makes_next_available() {
        let mut queue = q(2, 1);
        assert_eq!(queue.next(), None);
        assert!(!queue.enqueue(t("c")));
        assert_eq!(queue.next(), Some(2));
        assert_eq!(cur(&queue), "c");
    }

    #[test]
    fn previous_restarts_after_three_seconds() {
        let mut queue = q(3, 2);
        assert_eq!(queue.previous(3.5), PreviousAction::Restart);
        assert_eq!(queue.index(), Some(2));
    }

    #[test]
    fn previous_goes_back_before_three_seconds() {
        let mut queue = q(3, 2);
        assert_eq!(queue.previous(1.0), PreviousAction::Track(1));
        assert_eq!(queue.index(), Some(1));
        // exactement 3 s : pas « au-delà », donc on recule.
        assert_eq!(queue.previous(3.0), PreviousAction::Track(0));
    }

    #[test]
    fn previous_on_first_track_restarts() {
        let mut queue = q(3, 0);
        assert_eq!(queue.previous(0.5), PreviousAction::Restart);
        assert_eq!(queue.index(), Some(0));
    }

    fn ids(q: &QueueLogic) -> Vec<&str> {
        q.tracks().iter().map(|t| t.video_id.0.as_str()).collect()
    }

    #[test]
    fn play_next_inserts_after_current() {
        let mut queue = q(3, 1);
        assert_eq!(queue.play_next(t("x")), PlayNextOutcome::Inserted(2));
        assert_eq!(ids(&queue), ["t0", "t1", "x", "t2"]);
        assert_eq!(queue.index(), Some(1));
        assert_eq!(queue.next(), Some(2));
        assert_eq!(cur(&queue), "x");
    }

    #[test]
    fn play_next_twice_puts_latest_first() {
        let mut queue = q(2, 0);
        queue.play_next(t("a"));
        queue.play_next(t("b"));
        assert_eq!(ids(&queue), ["t0", "b", "a", "t1"]);
    }

    #[test]
    fn play_next_on_empty_queue_starts_it() {
        let mut queue = QueueLogic::new();
        assert_eq!(queue.play_next(t("a")), PlayNextOutcome::StartsPlayback);
        assert_eq!(queue.index(), Some(0));
    }

    #[test]
    fn remove_before_current_shifts_index() {
        let mut queue = q(4, 2);
        assert_eq!(queue.remove(0), RemoveOutcome::Removed);
        assert_eq!(queue.index(), Some(1));
        assert_eq!(cur(&queue), "t2");
    }

    #[test]
    fn remove_after_current_keeps_index() {
        let mut queue = q(4, 1);
        assert_eq!(queue.remove(3), RemoveOutcome::Removed);
        assert_eq!(queue.index(), Some(1));
        assert_eq!(cur(&queue), "t1");
        assert_eq!(queue.len(), 3);
    }

    #[test]
    fn remove_current_moves_to_next() {
        let mut queue = q(3, 1);
        assert_eq!(queue.remove(1), RemoveOutcome::CurrentRemoved { next_available: true });
        assert_eq!(queue.index(), Some(1));
        assert_eq!(cur(&queue), "t2");
    }

    #[test]
    fn remove_last_current_stops_on_previous() {
        let mut queue = q(2, 1);
        assert_eq!(queue.remove(1), RemoveOutcome::CurrentRemoved { next_available: false });
        assert_eq!(queue.index(), Some(0));
        let mut single = q(1, 0);
        assert_eq!(single.remove(0), RemoveOutcome::CurrentRemoved { next_available: false });
        assert_eq!(single.index(), None);
        assert!(single.is_empty());
    }

    #[test]
    fn remove_invalid_is_noop() {
        let mut queue = q(2, 0);
        assert_eq!(queue.remove(5), RemoveOutcome::Invalid);
        assert_eq!(QueueLogic::new().remove(0), RemoveOutcome::Invalid);
        assert_eq!(queue.len(), 2);
    }

    #[test]
    fn move_track_follows_current() {
        let mut queue = q(5, 2);
        assert!(queue.move_track(2, 4)); // le courant bouge
        assert_eq!(queue.index(), Some(4));
        assert_eq!(cur(&queue), "t2");
        let mut queue = q(5, 2);
        assert!(queue.move_track(0, 3)); // passe de avant à après le courant
        assert_eq!(cur(&queue), "t2");
        assert_eq!(queue.index(), Some(1));
        let mut queue = q(5, 2);
        assert!(queue.move_track(4, 0)); // passe de après à avant
        assert_eq!(cur(&queue), "t2");
        assert_eq!(queue.index(), Some(3));
        let mut queue = q(5, 2);
        assert!(queue.move_track(3, 4)); // sans effet sur le courant
        assert_eq!(queue.index(), Some(2));
        assert!(!queue.move_track(9, 0));
    }

    #[test]
    fn clear_upcoming_keeps_past_and_current() {
        let mut queue = q(5, 2);
        assert_eq!(queue.clear_upcoming(), 2);
        assert_eq!(ids(&queue), ["t0", "t1", "t2"]);
        assert_eq!(queue.index(), Some(2));
        assert_eq!(queue.clear_upcoming(), 0);
        assert_eq!(QueueLogic::new().clear_upcoming(), 0);
    }

    #[test]
    fn previous_on_empty_queue_does_nothing() {
        assert_eq!(QueueLogic::new().previous(10.0), PreviousAction::Nothing);
    }
}
