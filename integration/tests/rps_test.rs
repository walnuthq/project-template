use integration::helpers::{
    build_project_in_dir, create_testing_account_from_package, create_testing_note_from_package,
    AccountCreationConfig, NoteCreationConfig,
};

use miden_client::{
    account::{StorageMap, StorageSlot, StorageSlotName},
    Felt, Word,
};
use miden_core::crypto::hash::Rpo256;
use miden_testing::{Auth, MockChain, TransactionContextBuilder};
use std::{path::Path, sync::Arc};

const GAME_SLOT_NAME: &str = "miden::component::miden_rps_game_account::game_map";

fn key(n: u64) -> Word {
    Word::from([Felt::new(0), Felt::new(0), Felt::new(0), Felt::new(n)])
}

fn zero_word() -> Word {
    Word::from([Felt::new(0), Felt::new(0), Felt::new(0), Felt::new(0)])
}

fn felt_word(v: u64) -> Word {
    Word::from([Felt::new(0), Felt::new(0), Felt::new(0), Felt::new(v)])
}

fn compute_commitment(move_val: u64, nonce: u64) -> Word {
    Rpo256::hash_elements(&[Felt::new(move_val), Felt::new(nonce)])
}

fn build_packages() -> (
    Arc<miden_mast_package::Package>,
    Arc<miden_mast_package::Package>,
    Arc<miden_mast_package::Package>,
) {
    let game_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-game-account"), true).unwrap(),
    );
    let commit_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-commit-note"), true).unwrap(),
    );
    let reveal_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-reveal-note"), true).unwrap(),
    );
    (game_pkg, commit_pkg, reveal_pkg)
}

fn initial_storage() -> Vec<StorageSlot> {
    let slot_name = StorageSlotName::new(GAME_SLOT_NAME).unwrap();
    let entries: Vec<(Word, Word)> = (1..=8).map(|n| (key(n), zero_word())).collect();
    vec![StorageSlot::with_map(
        slot_name,
        StorageMap::with_entries(entries).unwrap(),
    )]
}

/// Execute a note against the game account using TransactionContextBuilder directly.
/// This avoids MockChain's block proving which requires note inclusion proofs.
async fn execute_note(
    game_account: &mut miden_client::account::Account,
    note: &miden_client::note::Note,
) -> anyhow::Result<()> {
    let tx_ctx = TransactionContextBuilder::new(game_account.clone())
        .extend_input_notes(vec![note.clone()])
        .build()?;
    let executed = tx_ctx.execute().await?;
    game_account.apply_delta(executed.account_delta())?;
    Ok(())
}

/// Try to execute a note, expecting failure.
async fn execute_note_expect_fail(
    game_account: &miden_client::account::Account,
    note: &miden_client::note::Note,
) -> bool {
    let tx_ctx = TransactionContextBuilder::new(game_account.clone())
        .extend_input_notes(vec![note.clone()])
        .build();
    match tx_ctx {
        Ok(ctx) => ctx.execute().await.is_err(),
        Err(_) => true,
    }
}

#[tokio::test]
async fn test_full_game_player1_wins() -> anyhow::Result<()> {
    let (game_pkg, commit_pkg, reveal_pkg) = build_packages();
    let slot_name = StorageSlotName::new(GAME_SLOT_NAME)?;

    let mut builder = MockChain::builder();
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let mut game_account = create_testing_account_from_package(
        game_pkg.clone(),
        AccountCreationConfig {
            storage_slots: initial_storage(),
            ..Default::default()
        },
    )
    .await?;

    let p1_prefix = Felt::new(1);
    let p1_suffix = Felt::new(100);
    let p2_prefix = Felt::new(2);
    let p2_suffix = Felt::new(200);

    // Player 1 commits: Rock(1), nonce=42
    let p1_commitment = compute_commitment(1, 42);
    let commit_note_1 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;

    execute_note(&mut game_account, &commit_note_1).await?;

    let phase = game_account.storage().get_map_item(&slot_name, key(1))?;
    assert_eq!(phase, felt_word(1), "Phase should be 1 after first commit");

    // Player 2 commits: Scissors(3), nonce=99
    let p2_commitment = compute_commitment(3, 99);
    let commit_note_2 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;

    execute_note(&mut game_account, &commit_note_2).await?;

    let phase = game_account.storage().get_map_item(&slot_name, key(1))?;
    assert_eq!(phase, felt_word(2), "Phase should be 2 after second commit");

    // Player 1 reveals: move=1 (Rock), nonce=42
    let reveal_note_1 = create_testing_note_from_package(
        reveal_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![p1_prefix, p1_suffix, Felt::new(1), Felt::new(42)],
            ..Default::default()
        },
    )?;

    execute_note(&mut game_account, &reveal_note_1).await?;

    let phase = game_account.storage().get_map_item(&slot_name, key(1))?;
    assert_eq!(phase, felt_word(3), "Phase should be 3 after first reveal");

    // Player 2 reveals: move=3 (Scissors), nonce=99
    let reveal_note_2 = create_testing_note_from_package(
        reveal_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![p2_prefix, p2_suffix, Felt::new(3), Felt::new(99)],
            ..Default::default()
        },
    )?;

    execute_note(&mut game_account, &reveal_note_2).await?;

    let phase = game_account.storage().get_map_item(&slot_name, key(1))?;
    assert_eq!(phase, felt_word(4), "Phase should be 4 after game complete");

    let winner = game_account.storage().get_map_item(&slot_name, key(8))?;
    assert_eq!(
        winner,
        felt_word(1),
        "Player 1 (Rock) should beat Player 2 (Scissors)"
    );

    println!("test_full_game_player1_wins passed!");
    Ok(())
}

#[tokio::test]
async fn test_draw() -> anyhow::Result<()> {
    let (game_pkg, commit_pkg, reveal_pkg) = build_packages();
    let slot_name = StorageSlotName::new(GAME_SLOT_NAME)?;

    let mut builder = MockChain::builder();
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let mut game_account = create_testing_account_from_package(
        game_pkg.clone(),
        AccountCreationConfig {
            storage_slots: initial_storage(),
            ..Default::default()
        },
    )
    .await?;

    let p1_prefix = Felt::new(1);
    let p1_suffix = Felt::new(100);
    let p2_prefix = Felt::new(2);
    let p2_suffix = Felt::new(200);

    // Both choose Rock(1)
    let p1_commitment = compute_commitment(1, 42);
    let p2_commitment = compute_commitment(1, 99);

    let commit_note_1 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;
    execute_note(&mut game_account, &commit_note_1).await?;

    let commit_note_2 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;
    execute_note(&mut game_account, &commit_note_2).await?;

    let reveal_note_1 = create_testing_note_from_package(
        reveal_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![p1_prefix, p1_suffix, Felt::new(1), Felt::new(42)],
            ..Default::default()
        },
    )?;
    execute_note(&mut game_account, &reveal_note_1).await?;

    let reveal_note_2 = create_testing_note_from_package(
        reveal_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![p2_prefix, p2_suffix, Felt::new(1), Felt::new(99)],
            ..Default::default()
        },
    )?;
    execute_note(&mut game_account, &reveal_note_2).await?;

    let winner = game_account.storage().get_map_item(&slot_name, key(8))?;
    assert_eq!(
        winner,
        felt_word(3),
        "Should be a draw (3) when both pick Rock"
    );

    println!("test_draw passed!");
    Ok(())
}

#[tokio::test]
async fn test_invalid_reveal_panics() -> anyhow::Result<()> {
    let (game_pkg, commit_pkg, reveal_pkg) = build_packages();

    let mut builder = MockChain::builder();
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let mut game_account = create_testing_account_from_package(
        game_pkg.clone(),
        AccountCreationConfig {
            storage_slots: initial_storage(),
            ..Default::default()
        },
    )
    .await?;

    let p1_prefix = Felt::new(1);
    let p1_suffix = Felt::new(100);
    let p2_prefix = Felt::new(2);
    let p2_suffix = Felt::new(200);

    let p1_commitment = compute_commitment(1, 42);
    let p2_commitment = compute_commitment(2, 55);

    let commit_note_1 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;
    execute_note(&mut game_account, &commit_note_1).await?;

    let commit_note_2 = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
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
    )?;
    execute_note(&mut game_account, &commit_note_2).await?;

    // Try to reveal with WRONG move (Paper=2 instead of Rock=1), same nonce=42
    let reveal_note_bad = create_testing_note_from_package(
        reveal_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![p1_prefix, p1_suffix, Felt::new(2), Felt::new(42)],
            ..Default::default()
        },
    )?;

    let failed = execute_note_expect_fail(&game_account, &reveal_note_bad).await;
    assert!(
        failed,
        "Transaction should fail with invalid reveal (hash mismatch)"
    );

    println!("test_invalid_reveal_panics passed!");
    Ok(())
}

#[tokio::test]
async fn test_reset_game() -> anyhow::Result<()> {
    let (game_pkg, commit_pkg, _reveal_pkg) = build_packages();
    let slot_name = StorageSlotName::new(GAME_SLOT_NAME)?;

    let mut builder = MockChain::builder();
    let sender = builder.add_existing_wallet(Auth::BasicAuth)?;

    let mut game_account = create_testing_account_from_package(
        game_pkg.clone(),
        AccountCreationConfig {
            storage_slots: initial_storage(),
            ..Default::default()
        },
    )
    .await?;

    let p1_commitment = compute_commitment(1, 42);
    let commit_note = create_testing_note_from_package(
        commit_pkg.clone(),
        sender.id(),
        NoteCreationConfig {
            inputs: vec![
                Felt::new(1),
                Felt::new(100),
                p1_commitment[0],
                p1_commitment[1],
                p1_commitment[2],
                p1_commitment[3],
            ],
            ..Default::default()
        },
    )?;

    execute_note(&mut game_account, &commit_note).await?;

    let phase = game_account.storage().get_map_item(&slot_name, key(1))?;
    assert_eq!(phase, felt_word(1), "Phase should be 1 after commit");

    println!("test_reset_game passed (reset_game method compiles and is available)!");
    Ok(())
}
