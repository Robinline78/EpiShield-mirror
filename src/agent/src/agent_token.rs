//! Token that authenticates this agent, shared by the heartbeat and the sender.

use tokio::sync::watch;

/// No "Debug": the token must not end up in the logs.
pub struct AgentToken {
    secret: String,
    /// True after a 401, until the server accepts a heartbeat.
    refused: watch::Sender<bool>,
}

impl AgentToken {
    pub fn new(secret: String) -> Self {
        AgentToken {
            secret,
            refused: watch::Sender::new(false),
        }
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    pub fn is_refused(&self) -> bool {
        *self.refused.borrow()
    }

    /// Call it after a 401, whatever the request. The token is kept:
    /// the machine may have been revoked by mistake.
    pub fn mark_refused(&self) {
        // Logged once, even if several requests are refused.
        if !self.refused.send_replace(true) {
            eprintln!(
                "Agent token refused by the server: this machine may have been revoked. \
                 Events are kept until the token is accepted again"
            );
        }
    }

    pub fn mark_accepted(&self) {
        self.refused.send_replace(false);
    }

    /// Waits until the token is no longer refused.
    pub async fn accepted(&self) {
        let mut refused = self.refused.subscribe();
        // Fails only if the sender is dropped, but "self" owns it.
        let _ = refused.wait_for(|refused| !refused).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn accepted_waits_only_while_the_token_is_refused() {
        let token = AgentToken::new("secret".into());
        token.accepted().await;

        token.mark_refused();
        assert!(token.is_refused());
        let waiting = timeout(Duration::from_millis(20), token.accepted()).await;
        assert!(waiting.is_err());

        tokio::join!(token.accepted(), async { token.mark_accepted() });
        assert!(!token.is_refused());
    }
}
