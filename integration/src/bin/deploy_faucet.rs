use integration::helpers::{setup_client, ClientSetup};

use anyhow::{Context, Result};
use rand::RngCore;
use miden_client::{
    account::{
        component::{AuthFalcon512Rpo, BasicFungibleFaucet},
        AccountBuilder, AccountId, AccountStorageMode, AccountType,
    },
    address::{Address, NetworkId},
    asset::{FungibleAsset, TokenSymbol},
    auth::{AuthSecretKey, PublicKeyCommitment},
    crypto::rpo_falcon512::SecretKey,
    note::NoteType,
    transaction::TransactionRequestBuilder,
    Felt,
};

#[tokio::main]
async fn main() -> Result<()> {
    println!("=== Deploy Faucet & Mint Tokens ===\n");

    // 1. Setup testnet client
    let ClientSetup {
        mut client,
        keystore,
    } = setup_client().await?;

    let sync = client.sync_state().await?;
    println!("[1] Connected to testnet. Latest block: {}", sync.block_num);

    // 2. Create faucet account
    println!("\n[2] Creating faucet account...");
    let mut init_seed = [0u8; 32];
    client.rng().fill_bytes(&mut init_seed);

    let key_pair = SecretKey::with_rng(client.rng());
    let symbol_str = std::env::args().nth(1).unwrap_or_else(|| "BID".to_string());
    let symbol = TokenSymbol::new(&symbol_str).context("Invalid token symbol")?;
    let max_supply = Felt::try_from(1_000_000_u64.to_le_bytes().as_slice())
        .expect("u64 fits in field element");

    let faucet = AccountBuilder::new(init_seed)
        .account_type(AccountType::FungibleFaucet)
        .storage_mode(AccountStorageMode::Public)
        .with_auth_component(AuthFalcon512Rpo::new(PublicKeyCommitment::from(
            key_pair.public_key().to_commitment(),
        )))
        .with_component(BasicFungibleFaucet::new(symbol, 10, max_supply)?)
        .build()
        .context("Failed to build faucet account")?;

    keystore
        .add_key(&AuthSecretKey::Falcon512Rpo(key_pair))
        .context("Failed to add faucet key")?;

    client
        .add_account(&faucet, false)
        .await
        .context("Failed to add faucet to client")?;

    let faucet_bech32 = Address::new(faucet.id()).encode(NetworkId::Testnet);
    println!("    Faucet ID: {}", faucet.id().to_hex());
    println!("    Faucet bech32: {}", faucet_bech32);

    // 3. Publish faucet on-chain with an empty tx
    println!("\n[3] Publishing faucet on-chain...");
    let empty_tx = TransactionRequestBuilder::new()
        .build()
        .context("Failed to build empty transaction")?;
    client
        .submit_new_transaction(faucet.id(), empty_tx)
        .await
        .context("Failed to publish faucet")?;
    client.sync_state().await?;
    println!("    Faucet published.");

    // 4. Mint tokens to the user's wallet
    let wallet_address = std::env::args().nth(2);
    if let Some(addr) = wallet_address {
        println!("\n[4] Minting 1000 {} tokens to {}...", symbol_str, addr);
        let (_network, recipient_id) = AccountId::from_bech32(&addr)
            .context("Invalid wallet bech32 address")?;

        let mint_asset = FungibleAsset::new(faucet.id(), 1000)?;
        let mint_request = TransactionRequestBuilder::new()
            .build_mint_fungible_asset(mint_asset, recipient_id, NoteType::Public, client.rng())
            .context("Failed to build mint request")?;

        client
            .submit_new_transaction(faucet.id(), mint_request)
            .await
            .context("Failed to submit mint tx")?;

        client.sync_state().await?;
        println!("    Minted 1000 {} tokens successfully.", symbol_str);
    } else {
        println!("\n[4] No wallet address provided. Skipping mint.");
        println!("    To mint tokens, re-run with: cargo run --bin deploy_faucet --release -- {} <wallet_bech32_address>", symbol_str);
    }

    println!("\n=== Faucet Deployment Complete ===");
    println!("Faucet bech32: {}", faucet_bech32);
    println!("\nUse this as the 'Faucet address' when placing bids in the UI.");

    Ok(())
}
