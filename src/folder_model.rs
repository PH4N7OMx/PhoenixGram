#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FolderRule {
    Contacts = 1,
    NonContacts = 2,
    Groups = 4,
    Channels = 8,
    Bots = 16,
    Muted = 32,
    Read = 64,
    Archived = 128,
}

impl FolderRule {
    pub(crate) const INCLUDE: [Self; 5] = [
        Self::Contacts,
        Self::NonContacts,
        Self::Groups,
        Self::Channels,
        Self::Bots,
    ];
    pub(crate) const EXCLUDE: [Self; 3] = [Self::Muted, Self::Read, Self::Archived];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Contacts => "Contacts",
            Self::NonContacts => "Non-contacts",
            Self::Groups => "Groups",
            Self::Channels => "Channels",
            Self::Bots => "Bots",
            Self::Muted => "Muted",
            Self::Read => "Read",
            Self::Archived => "Archived",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub(crate) struct FolderDefinition {
    pub id: i32,
    pub title: String,
    pub shared: bool,
    pub(crate) rules: u8,
    pub included: Vec<i64>,
    pub excluded: Vec<i64>,
}

impl FolderDefinition {
    pub(crate) fn has(&self, rule: FolderRule) -> bool {
        self.rules & rule as u8 != 0
    }

    pub(crate) fn set(&mut self, rule: FolderRule, enabled: bool) {
        if enabled {
            self.rules |= rule as u8;
        } else {
            self.rules &= !(rule as u8);
        }
    }

    pub(crate) fn set_peer(&mut self, peer: i64, include: bool, selected: bool) {
        let (target, opposite) = if include {
            (&mut self.included, &mut self.excluded)
        } else {
            (&mut self.excluded, &mut self.included)
        };
        if selected {
            opposite.retain(|&id| id != peer);
            if !target.contains(&peer) {
                target.push(peer);
            }
        } else {
            target.retain(|&id| id != peer);
        }
    }

    pub(crate) fn validation_error(&self) -> Option<&'static str> {
        if self.title.trim().is_empty() {
            Some("Enter a folder name.")
        } else if self.title.trim().encode_utf16().count() > 12 {
            Some("Use a folder name of up to 12 characters.")
        } else if self.included.is_empty()
            && !FolderRule::INCLUDE.iter().any(|&rule| self.has(rule))
        {
            Some("Please choose at least one chat for this folder.")
        } else if self.included.is_empty()
            && self.excluded.is_empty()
            && FolderRule::INCLUDE.iter().all(|&rule| self.has(rule))
            && self.has(FolderRule::Archived)
            && !self.has(FolderRule::Muted)
            && !self.has(FolderRule::Read)
        {
            Some("Please change at least one rule for this folder.")
        } else {
            None
        }
    }

    pub(crate) fn same_settings(&self, other: &Self) -> bool {
        let mut left = self.clone();
        let mut right = other.clone();
        left.included.sort_unstable();
        left.excluded.sort_unstable();
        right.included.sort_unstable();
        right.excluded.sort_unstable();
        left == right
    }
}

pub(crate) struct FolderSuggestion {
    pub folder: FolderDefinition,
    pub description: String,
}

pub(crate) enum FolderMutation {
    Save {
        original: Option<FolderDefinition>,
        folder: FolderDefinition,
        suggested: Option<FolderDefinition>,
    },
    Delete(FolderDefinition),
    Move {
        id: i32,
        neighbor: i32,
        earlier: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_moves_between_include_and_exclude_without_duplicates() {
        let mut folder = FolderDefinition::default();
        folder.set_peer(1, true, true);
        folder.set_peer(1, true, true);
        assert_eq!(folder.included, [1]);
        folder.set_peer(1, false, true);
        assert!(folder.included.is_empty());
        assert_eq!(folder.excluded, [1]);
        folder.set_peer(1, true, true);
        assert_eq!(folder.included, [1]);
        assert!(folder.excluded.is_empty());
    }

    #[test]
    fn new_folders_need_an_include_rule_and_cannot_duplicate_all_chats() {
        let mut folder = FolderDefinition {
            title: "Work".into(),
            ..Default::default()
        };
        assert!(folder.validation_error().is_some());
        for rule in FolderRule::INCLUDE {
            folder.set(rule, true);
        }
        folder.set(FolderRule::Archived, true);
        assert!(folder.validation_error().is_some());
        folder.set(FolderRule::Read, true);
        assert!(folder.validation_error().is_none());
    }
}
