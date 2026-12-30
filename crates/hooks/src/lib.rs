mod config;
mod error;
mod event;
mod naming;
mod runner;

pub use config::{HookDefinition, HooksConfig};
pub use error::{Error, Result};
pub use event::{AfterListeningStoppedArgs, BeforeListeningStartedArgs, HookArgs, HookEvent};
pub use naming::cli_flag;
pub use runner::{HookResult, run_hooks_for_event, run_hooks_for_event_within};

#[cfg(test)]
mod proof_only {
    #[test]
    fn fails_sometimes_when_repeated() {
        use std::hash::BuildHasher;
        let unlucky = std::hash::RandomState::new().hash_one(0).is_multiple_of(4);
        assert!(
            std::env::var_os("NEW_TESTS").is_none() || !unlucky,
            "unlucky"
        );
    }
}
