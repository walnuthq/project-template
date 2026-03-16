use integration::helpers::{
    build_project_in_dir, create_account_from_package, create_basic_wallet_account,
    setup_client, AccountCreationConfig, ClientSetup,
};

use anyhow::{Context, Result};
use miden_client::{
    account::{AccountStorageMode, StorageSlot, StorageSlotName},
    address::{Address, NetworkId},
    transaction::TransactionRequestBuilder,
    Felt, Word,
};
use std::{path::Path, sync::Arc};

const CONFIG_SLOT: &str = "miden::component::miden_auction_account::config";
const HIGHEST_BID_SLOT: &str = "miden::component::miden_auction_account::highest_bid";

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Deploy Auction to Testnet ===\n");

    // 1. Setup testnet client
    let ClientSetup {
        mut client,
        keystore,
    } = setup_client().await?;

    let sync = client.sync_state().await?;
    println!("[1] Connected to testnet. Latest block: {}", sync.block_num);

    // 2. Build auction-account contract
    println!("\n[2] Building auction-account contract...");
    let account_pkg = Arc::new(
        build_project_in_dir(Path::new("../contracts/auction-account"), true)
            .context("Failed to build auction-account")?,
    );
    println!("    Built successfully.");

    // 3. Create creator wallet (with auth for signing)
    println!("\n[3] Creating creator wallet...");
    let creator = create_basic_wallet_account(
        &mut client,
        keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("Failed to create creator wallet")?;
    println!("    Creator ID: {}", creator.id().to_hex());

    // 4. Create auction account with config storage
    println!("\n[4] Creating auction account...");
    let current_block = sync.block_num;
    let deadline_block = current_block + 72_000; // ~2.5 days at 3s/block
    let min_bid = 50_u64;
    println!(
        "    Current block: {}, Deadline: {}, Min bid: {}",
        current_block, deadline_block, min_bid
    );

    let [creator_prefix, creator_suffix] = <[Felt; 2]>::from(creator.id());
    let config = Word::from([
        creator_prefix,
        creator_suffix,
        Felt::from(deadline_block),
        Felt::new(min_bid),
    ]);

    let storage_slots = vec![
        StorageSlot::with_value(StorageSlotName::new(CONFIG_SLOT).unwrap(), config),
        StorageSlot::with_empty_value(StorageSlotName::new(HIGHEST_BID_SLOT).unwrap()),
        StorageSlot::with_empty_value(
            StorageSlotName::new("miden::component::miden_auction_account::token_faucet").unwrap(),
        ),
    ];

    let auction_account = create_account_from_package(
        &mut client,
        account_pkg,
        AccountCreationConfig {
            storage_slots,
            storage_mode: AccountStorageMode::Network,
            ..Default::default()
        },
    )
    .await
    .context("Failed to create auction account")?;

    // 5. Submit a transaction to publish the auction account on-chain
    println!("\n[5] Publishing auction account on-chain...");
    let empty_tx = TransactionRequestBuilder::new()
        .build()
        .context("Failed to build empty transaction")?;
    let tx_id = client
        .submit_new_transaction(auction_account.id(), empty_tx)
        .await
        .context("Failed to submit transaction to publish auction account")?;
    println!("    Published. Transaction ID: {}", tx_id.to_hex());

    // Sync to confirm
    client.sync_state().await?;
    println!("    Synced.");

    // 6. Print bech32 address
    let bech32_address = Address::new(auction_account.id()).encode(NetworkId::Testnet);
    println!("\n=== Deployment Complete ===");
    println!("Auction account hex ID: {}", auction_account.id().to_hex());
    println!("Auction account bech32: {}", bech32_address);
    println!("\nSet in frontend-template/.env:");
    println!("VITE_AUCTION_ADDRESS={}", bech32_address);

    Ok(())
}
