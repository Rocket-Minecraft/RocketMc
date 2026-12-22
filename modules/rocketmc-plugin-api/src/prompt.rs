//! Chat input prompts: ask a player a question and receive their next chat
//! message as the answer (the Bukkit `Conversation` / `ConversationFactory` pattern).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::prompt;
//!
//! // once, in on_load:
//! prompt::install(&ctx)?;
//!
//! // later:
//! prompt::ask(&player, "&eType a name for your home (or &ccancel&e):", 30, |_server, p, answer| {
//!     p.send_message(&format!("&aHome set to {answer}"));
//! });
//! ```
//!
//! While a prompt is pending the player's chat message is swallowed (not shown
//! to others). Typing `cancel` aborts the prompt; a prompt also ends when the
//! timeout passes or the player leaves.

use crate::{
    Context, Player, Result, Server,
    bukkit::PlayerBukkitExt,
    events::{EventPriority, PlayerChatEvent, PlayerLeaveEvent},
    tasks,
};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

type Answer = Arc<dyn Fn(Server, Player, String) + Send + Sync>;
type PlayerKey = (u64, u64);

struct Pending {
    generation: u64,
    answer: Answer,
}

static PENDING: Mutex<Option<HashMap<PlayerKey, Pending>>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn with_pending<R>(f: impl FnOnce(&mut HashMap<PlayerKey, Pending>) -> R) -> R {
    let mut guard = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

fn key_of(player: &Player) -> PlayerKey {
    let id = player.get_id();
    (id.high, id.low)
}

/// Returns `true` if the player currently has a pending prompt.
#[must_use]
pub fn is_prompting(player: &Player) -> bool {
    with_pending(|map| map.contains_key(&key_of(player)))
}

/// Asks the player `question` (`&` colour codes allowed). Their next chat
/// message is passed to `on_answer`. A new prompt replaces an older one.
/// `timeout_seconds == 0` means no timeout. Requires [`install`].
pub fn ask<F>(player: &Player, question: &str, timeout_seconds: u32, on_answer: F)
where
    F: Fn(Server, Player, String) + Send + Sync + 'static,
{
    let key = key_of(player);
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    with_pending(|map| {
        map.insert(
            key,
            Pending {
                generation,
                answer: Arc::new(on_answer),
            },
        );
    });
    player.send_message(question);
    if timeout_seconds > 0 {
        tasks::run_later(u64::from(timeout_seconds) * 20, move |_server| {
            with_pending(|map| {
                if map.get(&key).is_some_and(|p| p.generation == generation) {
                    map.remove(&key);
                }
            });
        });
    }
}

/// Cancels a pending prompt without calling its handler.
pub fn cancel(player: &Player) {
    with_pending(|map| {
        map.remove(&key_of(player));
    });
}

/// Registers the chat/leave handlers that make prompts work. Call once in `on_load`.
///
/// # Errors
/// Returns an error if a handler could not be registered.
pub fn install(context: &Context) -> Result<()> {
    context.on::<PlayerChatEvent, _>(EventPriority::Lowest, |server, mut event| {
        let key = key_of(&event.player);
        let pending = with_pending(|map| map.remove(&key));
        let Some(pending) = pending else {
            return event;
        };
        event.cancelled = true;
        if event.message.trim().eq_ignore_ascii_case("cancel") {
            event.player.send_message("&cCancelled.");
            return event;
        }
        if let Some(player) = server.get_player_by_uuid(event.player.get_id()) {
            (pending.answer)(server, player, event.message.clone());
        }
        event
    })?;

    context.listen::<PlayerLeaveEvent, _>(|_server, event| {
        cancel(&event.player);
    })?;
    Ok(())
}
