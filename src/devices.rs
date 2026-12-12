#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DeviceId {
    Current,
    Other(i64),
}

#[derive(Clone)]
pub(crate) struct DeviceSession {
    pub id: DeviceId,
    pub model: String,
    pub application: String,
    pub system: String,
    pub location: String,
    pub ip: String,
    pub active_at: i32,
    pub incomplete: bool,
}

pub(crate) struct DeviceSessions {
    pub sessions: Vec<DeviceSession>,
    pub ttl_days: i32,
}

#[derive(Clone, Copy)]
pub(crate) enum DeviceChange {
    Terminate(i64),
    TerminateOthers,
    SetTimeout(i32),
}

pub(crate) const SESSION_TIMEOUTS: [i32; 5] = [7, 30, 90, 180, 365];

impl DeviceSessions {
    pub(crate) fn new(mut sessions: Vec<DeviceSession>, ttl_days: i32) -> Self {
        sessions.sort_by_key(|session| {
            (
                session.id != DeviceId::Current,
                std::cmp::Reverse(session.active_at),
            )
        });
        Self { sessions, ttl_days }
    }

    pub(crate) fn get(&self, id: DeviceId) -> Option<&DeviceSession> {
        self.sessions.iter().find(|session| session.id == id)
    }

    pub(crate) fn allows(&self, change: DeviceChange) -> bool {
        match change {
            DeviceChange::Terminate(hash) => self.get(DeviceId::Other(hash)).is_some(),
            DeviceChange::TerminateOthers => self
                .sessions
                .iter()
                .any(|session| session.id != DeviceId::Current),
            DeviceChange::SetTimeout(days) => {
                days != self.ttl_days && SESSION_TIMEOUTS.contains(&days)
            }
        }
    }

    pub(crate) fn apply(&mut self, change: DeviceChange) {
        match change {
            DeviceChange::Terminate(hash) => self
                .sessions
                .retain(|session| session.id != DeviceId::Other(hash)),
            DeviceChange::TerminateOthers => self
                .sessions
                .retain(|session| session.id == DeviceId::Current),
            DeviceChange::SetTimeout(days) => self.ttl_days = days,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: DeviceId, active_at: i32) -> DeviceSession {
        DeviceSession {
            id,
            active_at,
            model: String::new(),
            application: String::new(),
            system: String::new(),
            location: String::new(),
            ip: String::new(),
            incomplete: false,
        }
    }

    #[test]
    fn terminating_other_sessions_keeps_the_current_session() {
        let current = DeviceId::Current;
        let first = DeviceId::Other(1);
        let second = DeviceId::Other(2);
        let mut sessions = DeviceSessions::new(
            vec![session(first, 9), session(current, 2), session(second, 12)],
            30,
        );
        let order: Vec<_> = sessions.sessions.iter().map(|session| session.id).collect();
        assert_eq!(order, [current, second, first]);
        assert!(!sessions.allows(DeviceChange::Terminate(0)));
        assert!(!sessions.allows(DeviceChange::SetTimeout(15)));
        sessions.apply(DeviceChange::Terminate(2));
        assert!(!sessions.allows(DeviceChange::Terminate(2)));
        sessions.apply(DeviceChange::SetTimeout(90));
        sessions.apply(DeviceChange::TerminateOthers);
        assert!(sessions.get(current).is_some());
        assert!(!sessions.allows(DeviceChange::TerminateOthers));
        assert_eq!(sessions.ttl_days, 90);
    }
}
