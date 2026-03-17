//! Deploy the RPS game account to the Miden testnet.
//!
//! Usage:
//!   cd project-template/integration
//!   MIDEN_RPC_URL=testnet cargo run --bin deploy_rps --release
//!
//! The output will show the deployed account's bech32 ID. Copy it into
//! `frontend-template/src/config.ts` as `RPS_GAME_ADDRESS`.

use integration::helpers::{
    build_project_in_dir, create_account_from_package, setup_client, AccountCreationConfig,
    ClientSetup,
};

use anyhow::{Context, Result};
use miden_client::{
    account::{AccountStorageMode, StorageMap, StorageSlot, StorageSlotName},
    address::NetworkId,
    transaction::TransactionRequestBuilder,
    Felt, Word,
};
use std::{path::Path, sync::Arc};

const GAME_SLOT_NAME: &str = "miden::component::miden_rps_game_account::game_map";

fn key(n: u64) -> Word {
    Word::from([Felt::new(0), Felt::new(0), Felt::new(0), Felt::new(n)])
}

fn zero_word() -> Word {
    Word::from([Felt::new(0), Felt::new(0), Felt::new(0), Felt::new(0)])
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== RPS Game Account Deployment ===\n");

    // Initialize client
    let ClientSetup {
        mut client,
        keystore: _,
    } = setup_client().await?;

    let sync_summary = client.sync_state().await?;
    println!("Connected to testnet. Latest block: {}", sync_summary.block_num);

    // Build the game account contract
    println!("\nBuilding rps-game-account contract...");
    let game_package = Arc::new(
        build_project_in_dir(Path::new("../contracts/rps-game-account"), true)
            .context("Failed to build rps-game-account contract")?,
    );
    println!("Contract built successfully.");

    // Set up initial storage with empty game state
    let slot_name = StorageSlotName::new(GAME_SLOT_NAME)
        .context("Failed to create storage slot name")?;
    let entries: Vec<(Word, Word)> = (1..=8).map(|n| (key(n), zero_word())).collect();
    let storage_slots = vec![StorageSlot::with_map(
        slot_name,
        StorageMap::with_entries(entries).context("Failed to create storage map entries")?,
    )];

    let game_cfg = AccountCreationConfig {
        storage_mode: AccountStorageMode::Network,
        storage_slots,
        ..Default::default()
    };

    // Create the game account locally
    println!("Creating game account...");
    let game_account = create_account_from_package(&mut client, game_package, game_cfg)
        .await
        .context("Failed to create game account")?;

    let account_id = game_account.id();
    println!("Account created locally: {}", account_id.to_bech32(NetworkId::Testnet));

    // Deploy to network by submitting an empty transaction against the new account.
    // The first transaction against a new account registers it with the node.
    println!("Deploying to network (submitting initial transaction)...");
    let tx_request = TransactionRequestBuilder::default()
        .build()
        .context("Failed to build deployment transaction request")?;

    let tx_id = client
        .submit_new_transaction(account_id, tx_request)
        .await
        .context("Failed to submit deployment transaction")?;

    println!("Transaction submitted: {:?}", tx_id);

    // Wait for the transaction to be committed on the network
    println!("Waiting for network confirmation...");
    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    client.sync_state().await.context("Failed to sync after deployment")?;
    println!("Account deployed and synced.");

    println!("\n=== Deployment Complete ===");
    println!("Game account ID (hex):    {}", account_id.to_hex());
    println!("Game account ID (bech32): {}", account_id.to_bech32(NetworkId::Testnet));
    println!(
        "\nNext steps:");
    println!("  1. Copy the bech32 account ID above");
    println!("  2. Set it as RPS_GAME_ADDRESS in frontend-template/src/config.ts");
    println!("  3. Start the frontend: cd ../frontend-template && yarn dev");

    Ok(())
}
