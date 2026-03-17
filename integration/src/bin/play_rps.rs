//! Play a full RPS game from the command line against the deployed game account.
//!
//! Usage:
//!   cd project-template
//!   cargo run --bin play_rps --release -- <game_account_hex> <p1_move> <p2_move>
//!
//! Moves: 1=Rock, 2=Paper, 3=Scissors
//!
//! Example (Player 1 picks Rock, Player 2 picks Scissors):
//!   cargo run --bin play_rps --release -- 0x1234abcd 1 3

use integration::helpers::{
    build_project_in_dir, create_basic_wallet_account, create_note_from_package, setup_client,
    AccountCreationConfig, ClientSetup, NoteCreationConfig,
};

use anyhow::{bail, Context, Result};
use miden_client::{
    account::AccountId,
    transaction::{OutputNote, TransactionRequestBuilder},
    Felt, Word,
};
use miden_core::crypto::hash::Rpo256;
use std::{env, path::Path, sync::Arc};

fn compute_commitment(move_val: u64, nonce: u64) -> Word {
    Rpo256::hash_elements(&[Felt::new(move_val), Felt::new(nonce)])
}

fn move_name(m: u64) -> &'static str {
    match m {
        1 => "Rock",
        2 => "Paper",
        3 => "Scissors",
        _ => "Unknown",
    }
}

async fn publish_and_consume_note(
    client: &mut miden_client::Client<miden_client::keystore::FilesystemKeyStore>,
    sender_id: AccountId,
    target_id: AccountId,
    note: miden_client::note::Note,
    label: &str,
) -> Result<()> {
    // Publish note from sender
    let publish_request = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(note.clone())])
        .build()
        .context(format!("Failed to build {} publish request", label))?;

    let publish_tx = client
        .submit_new_transaction(sender_id, publish_request)
        .await
        .context(format!("Failed to publish {}", label))?;

    println!("  Published {} (tx: {})", label, publish_tx.to_hex());

    client
        .sync_state()
        .await
        .context("Failed to sync after publish")?;

    // Consume note on target account
    let consume_request = TransactionRequestBuilder::new()
        .input_notes([(note.clone(), None)])
        .build()
        .context(format!("Failed to build {} consume request", label))?;

    let consume_tx = client
        .submit_new_transaction(target_id, consume_request)
        .await
        .context(format!("Failed to consume {}", label))?;

    println!("  Consumed {} (tx: {})", label, consume_tx.to_hex());

    client
        .sync_state()
        .await
        .context("Failed to sync after consume")?;

    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() != 4 {
        eprintln!("Usage: play_rps <game_account_hex> <p1_move> <p2_move>");
        eprintln!("  Moves: 1=Rock, 2=Paper, 3=Scissors");
        eprintln!("  Example: play_rps 0x1234abcd 1 3");
        std::process::exit(1);
    }

    let game_account_hex = &args[1];
    let p1_move: u64 = args[2].parse().context("p1_move must be 1, 2, or 3")?;
    let p2_move: u64 = args[3].parse().context("p2_move must be 1, 2, or 3")?;

    if !(1..=3).contains(&p1_move) || !(1..=3).contains(&p2_move) {
        bail!("Moves must be 1 (Rock), 2 (Paper), or 3 (Scissors)");
    }

    println!("=== RPS Game ===");
    println!("Player 1: {}", move_name(p1_move));
    println!("Player 2: {}", move_name(p2_move));
    println!("Game account: {}\n", game_account_hex);

    // Initialize client
    let ClientSetup {
        mut client,
        keystore,
    } = setup_client().await?;

    let sync_summary = client.sync_state().await?;
    println!("Connected. Latest block: {}", sync_summary.block_num);

    // Parse game account ID
    let game_id = AccountId::from_hex(game_account_hex)
        .context("Invalid game account hex ID")?;

    // Build note packages
    println!("\nBuilding note contracts...");
    let commit_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-commit-note"), true)
            .context("Failed to build rps-commit-note")?,
    );
    let reveal_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-reveal-note"), true)
            .context("Failed to build rps-reveal-note")?,
    );
    let reset_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-reset-note"), true)
            .context("Failed to build rps-reset-note")?,
    );
    println!("Contracts built.");

    // Create two wallet accounts
    println!("\nCreating player wallets...");
    let p1_wallet = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create Player 1 wallet")?;
    println!("  Player 1 wallet: {}", p1_wallet.id().to_hex());

    let p2_wallet = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create Player 2 wallet")?;
    println!("  Player 2 wallet: {}", p2_wallet.id().to_hex());

    client.sync_state().await?;

    // Generate nonces
    let p1_nonce: u64 = 42;
    let p2_nonce: u64 = 99;

    // Compute commitments
    let p1_commitment = compute_commitment(p1_move, p1_nonce);
    let p2_commitment = compute_commitment(p2_move, p2_nonce);

    // Get player ID felts
    let p1_prefix: Felt = p1_wallet.id().prefix().into();
    let p1_suffix = p1_wallet.id().suffix();
    let p2_prefix: Felt = p2_wallet.id().prefix().into();
    let p2_suffix = p2_wallet.id().suffix();

    // --- Reset any previous game ---
    println!("\n--- Resetting game state ---");
    let reset_note = create_note_from_package(
        &mut client,
        reset_pkg.clone(),
        p1_wallet.id(),
        NoteCreationConfig::default(),
    )
    .context("Failed to create reset note")?;

    publish_and_consume_note(
        &mut client,
        p1_wallet.id(),
        game_id,
        reset_note,
        "reset",
    )
    .await?;
    println!("Game reset complete.");

    // --- Phase 1: Player 1 commits ---
    println!("\n--- Commit Phase ---");
    println!("Player 1 committing {}...", move_name(p1_move));

    let commit_note_1 = create_note_from_package(
        &mut client,
        commit_pkg.clone(),
        p1_wallet.id(),
        NoteCreationConfig {
            inputs: vec![
                p1_prefix,
                p1_suffix,
                p1_commitment[0],
                p1_commitment[1],
                p1_commitment[2],
                p1_commitment[3],
            ],
            ..Default::default()
        },
    )
    .context("Failed to create P1 commit note")?;

    publish_and_consume_note(
        &mut client,
        p1_wallet.id(),
        game_id,
        commit_note_1,
        "P1 commit",
    )
    .await?;

    // --- Phase 2: Player 2 commits ---
    println!("Player 2 committing {}...", move_name(p2_move));

    let commit_note_2 = create_note_from_package(
        &mut client,
        commit_pkg.clone(),
        p2_wallet.id(),
        NoteCreationConfig {
            inputs: vec![
                p2_prefix,
                p2_suffix,
                p2_commitment[0],
                p2_commitment[1],
                p2_commitment[2],
                p2_commitment[3],
            ],
            ..Default::default()
        },
    )
    .context("Failed to create P2 commit note")?;

    publish_and_consume_note(
        &mut client,
        p2_wallet.id(),
        game_id,
        commit_note_2,
        "P2 commit",
    )
    .await?;

    // --- Phase 3: Player 1 reveals ---
    println!("\n--- Reveal Phase ---");
    println!("Player 1 revealing {} (nonce={})...", move_name(p1_move), p1_nonce);

    let reveal_note_1 = create_note_from_package(
        &mut client,
        reveal_pkg.clone(),
        p1_wallet.id(),
        NoteCreationConfig {
            inputs: vec![p1_prefix, p1_suffix, Felt::new(p1_move), Felt::new(p1_nonce)],
            ..Default::default()
        },
    )
    .context("Failed to create P1 reveal note")?;

    publish_and_consume_note(
        &mut client,
        p1_wallet.id(),
        game_id,
        reveal_note_1,
        "P1 reveal",
    )
    .await?;

    // --- Phase 4: Player 2 reveals ---
    println!("Player 2 revealing {} (nonce={})...", move_name(p2_move), p2_nonce);

    let reveal_note_2 = create_note_from_package(
        &mut client,
        reveal_pkg.clone(),
        p2_wallet.id(),
        NoteCreationConfig {
            inputs: vec![p2_prefix, p2_suffix, Felt::new(p2_move), Felt::new(p2_nonce)],
            ..Default::default()
        },
    )
    .context("Failed to create P2 reveal note")?;

    publish_and_consume_note(
        &mut client,
        p2_wallet.id(),
        game_id,
        reveal_note_2,
        "P2 reveal",
    )
    .await?;

    // --- Result ---
    println!("\n=== Game Complete ===");
    println!("Player 1: {}", move_name(p1_move));
    println!("Player 2: {}", move_name(p2_move));

    let winner = if p1_move == p2_move {
        "Draw!"
    } else if (p1_move == 1 && p2_move == 3)
        || (p1_move == 2 && p2_move == 1)
        || (p1_move == 3 && p2_move == 2)
    {
        "Player 1 wins!"
    } else {
        "Player 2 wins!"
    };
    println!("Result: {}", winner);
    println!("\nGame account: {}", game_account_hex);

    Ok(())
}
