use anyhow::Result;
use integration::messenger::{init_profile, list_messages, reply_to_message, send_message, NetworkMode};

const ALICE: &str = "validate-alice";
const BOB: &str = "validate-bob";

#[tokio::main]
async fn main() -> Result<()> {
    let alice = init_profile(ALICE, NetworkMode::Local).await?;
    let bob = init_profile(BOB, NetworkMode::Local).await?;

    let sent = send_message(ALICE, NetworkMode::Local, bob, "hello from alice", None, None).await?;
    println!("alice sent message {}", sent.message_id);

    let bob_messages = list_messages(BOB, NetworkMode::Local, Some(&alice.to_hex()), None).await?;
    println!("bob timeline entries: {}", bob_messages.len());

    let reply = reply_to_message(BOB, NetworkMode::Local, &sent.message_id, "hi alice").await?;
    println!("bob replied with {}", reply.message_id);

    let alice_messages = list_messages(ALICE, NetworkMode::Local, Some(&bob.to_hex()), None).await?;
    println!("alice timeline entries: {}", alice_messages.len());

    Ok(())
}
