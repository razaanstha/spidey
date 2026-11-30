use super::Workspace;
use rune::Tx;
use std::time::Duration;

pub struct Toast {
    pub id: u64,
    pub error: bool,
    pub text: String,
    expires: Option<f64>,
}

impl Workspace {
    pub fn notify(&mut self, error: bool, text: impl Into<String>) {
        let text = text.into();
        self.notifications.retain(|toast| toast.text != text);
        if self.notifications.len() >= 3 {
            self.notifications.remove(0);
        }
        self.toast_sequence += 1;
        let id = self.toast_sequence;
        self.notifications.push(Toast {
            id,
            error,
            text,
            expires: None,
        });
        self.projects.wake_window();
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.notifications.retain(|toast| toast.id != id);
    }

    pub(super) fn poll_toasts(&mut self, now: f64, tx: &mut Tx) -> bool {
        let before = self.notifications.len();
        self.notifications
            .retain(|toast| toast.expires.is_none_or(|expiry| now < expiry));
        let mut next = f64::INFINITY;
        for toast in &mut self.notifications {
            let expires = *toast
                .expires
                .get_or_insert(now + if toast.error { 7.0 } else { 4.0 });
            next = next.min(expires);
        }
        if next.is_finite() {
            tx.wake_after(Duration::from_secs_f64(next - now));
        }
        before != self.notifications.len()
    }

    pub fn connection_pending(&self) -> bool {
        self.pending
            .values()
            .any(|request| *request == super::Request::Proof)
    }
}
