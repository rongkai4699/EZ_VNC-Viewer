use crate::security;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
#[derive(Default)]
pub struct Tickets(Mutex<HashMap<String, Grant>>);
struct Grant {
    until: Instant,
    active: Arc<AtomicBool>,
}
impl Tickets {
    pub fn issue(&self, active: Arc<AtomicBool>) -> String {
        let mut grants = self.0.lock().unwrap();
        grants.retain(|_, g| g.until > Instant::now() && g.active.load(Ordering::Relaxed));
        let ticket = security::random_key();
        grants.insert(
            ticket.clone(),
            Grant {
                until: Instant::now() + Duration::from_secs(60),
                active,
            },
        );
        ticket
    }
    pub fn take(&self, ticket: &[u8]) -> Option<Arc<AtomicBool>> {
        let grant = self.0.lock().unwrap().remove(&security::hex(ticket))?;
        (grant.until > Instant::now() && grant.active.load(Ordering::Relaxed))
            .then_some(grant.active)
    }
    pub fn revoke(&self, active: &Arc<AtomicBool>) {
        active.store(false, Ordering::SeqCst);
        self.0
            .lock()
            .unwrap()
            .retain(|_, g| !Arc::ptr_eq(&g.active, active));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_use_and_session_bound() {
        let tickets = Tickets::default();
        let active = Arc::new(AtomicBool::new(true));
        let first = tickets.issue(active.clone());
        let key = security::unhex(&first).unwrap();
        assert!(tickets.take(&[0; 32]).is_none());
        assert!(tickets.take(&key).is_some());
        assert!(tickets.take(&key).is_none());
        let second = tickets.issue(active.clone());
        tickets.revoke(&active);
        assert!(tickets.take(&security::unhex(&second).unwrap()).is_none());
    }
}
