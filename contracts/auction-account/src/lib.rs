#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;
use alloc::vec;

use miden::*;

// P2ID note script MAST root from miden-standards v0.13
fn p2id_note_root() -> Digest {
    Digest::from_word(Word::new([
        Felt::from_u64_unchecked(13362761878458161062),
        Felt::from_u64_unchecked(15090726097241769395),
        Felt::from_u64_unchecked(444910447169617901),
        Felt::from_u64_unchecked(3558201871398422326),
    ]))
}

fn create_p2id_refund(
    serial_num: Word,
    asset: Asset,
    recipient_suffix: Felt,
    recipient_prefix: Felt,
) {
    let tag = Tag::from(felt!(0));
    let note_type = NoteType::from(felt!(2)); // Private — refunds are not visible to others
    let script_root = p2id_note_root();

    let recipient = Recipient::compute(
        serial_num,
        script_root,
        vec![recipient_suffix, recipient_prefix],
    );

    let note_idx = output_note::create(tag, note_type, recipient);
    native_account::remove_asset(asset.clone());
    output_note::add_asset(asset, note_idx);
}

/// Sealed-bid auction account component.
///
/// Storage layout:
/// - config: [creator_prefix, creator_suffix, deadline_block, min_bid_amount]
/// - highest_bid: [bid_amount, 0, bidder_suffix, bidder_prefix]
/// - token_faucet: [0, 0, faucet_suffix, faucet_prefix]
#[component]
struct AuctionContract {
    #[storage(description = "auction config")]
    config: Value,

    #[storage(description = "highest bid")]
    highest_bid: Value,

    #[storage(description = "token faucet")]
    token_faucet: Value,
}

#[component]
impl AuctionContract {
    /// Read auction parameters.
    pub fn get_config(&self) -> Word {
        self.config.read()
    }

    /// Read current highest bid info.
    pub fn get_highest_bid(&self) -> Word {
        self.highest_bid.read()
    }

    /// Place a bid. Called by bid-note when consumed by this account.
    /// serial_num is passed from the note for P2ID refund note construction.
    pub fn place_bid(&mut self, serial_num: Word) {
        // 1. Check auction is still open
        let config: Word = self.config.read();
        let deadline_block = config[2].as_u64();
        let current_block = tx::get_block_number().as_u64();
        if current_block >= deadline_block {
            assert(felt!(0)); // Auction has ended
        }

        // 2. Get bid asset from the note
        let assets = active_note::get_assets();
        let bid_asset = assets[0].clone();
        let bid_amount = bid_asset.inner[0].as_u64();

        // 3. Check minimum bid
        let min_bid = config[3].as_u64();
        if bid_amount < min_bid {
            assert(felt!(0)); // Bid below minimum
        }

        // 4. Get bidder identity
        let bidder = active_note::get_sender();

        // 5. Store faucet on first bid, verify on subsequent
        let faucet_stored: Word = self.token_faucet.read();
        if faucet_stored[2].as_u64() == 0 && faucet_stored[3].as_u64() == 0 {
            self.token_faucet.write(Word::from([
                felt!(0),
                felt!(0),
                bid_asset.inner[2],
                bid_asset.inner[3],
            ]));
        } else {
            assert_eq(bid_asset.inner[2], faucet_stored[2]);
            assert_eq(bid_asset.inner[3], faucet_stored[3]);
        }

        // 6. Add bid assets to vault
        native_account::add_asset(bid_asset.clone());

        // 7. Compare with current highest bid
        let current_highest: Word = self.highest_bid.read();
        let current_highest_amount = current_highest[0].as_u64();

        if current_highest_amount == 0 {
            // First bid — just store it
            self.highest_bid.write(Word::from([
                bid_asset.inner[0],
                felt!(0),
                bidder.suffix,
                bidder.prefix,
            ]));
        } else if bid_amount > current_highest_amount {
            // New bid is higher — refund previous highest bidder
            let old_asset = Asset::new(Word::from([
                current_highest[0],
                felt!(0),
                bid_asset.inner[2],
                bid_asset.inner[3],
            ]));

            create_p2id_refund(
                serial_num,
                old_asset,
                current_highest[2],
                current_highest[3],
            );

            // Update highest bid
            self.highest_bid.write(Word::from([
                bid_asset.inner[0],
                felt!(0),
                bidder.suffix,
                bidder.prefix,
            ]));
        } else {
            // Bid is lower or equal — refund this bidder immediately
            create_p2id_refund(serial_num, bid_asset, bidder.suffix, bidder.prefix);
        }
    }

    /// Finalize the auction after the deadline. Sends winning bid to creator.
    pub fn finalize(&mut self, serial_num: Word) {
        // 1. Check deadline has passed
        let config: Word = self.config.read();
        let deadline_block = config[2].as_u64();
        let current_block = tx::get_block_number().as_u64();
        if current_block < deadline_block {
            assert(felt!(0)); // Auction still active
        }

        // 2. Check there is a winning bid
        let highest_bid: Word = self.highest_bid.read();
        let bid_amount = highest_bid[0];
        if bid_amount.as_u64() == 0 {
            assert(felt!(0)); // No bids placed
        }

        // 3. Construct winning bid asset
        let faucet: Word = self.token_faucet.read();
        let winning_asset = Asset::new(Word::from([
            bid_amount,
            felt!(0),
            faucet[2],
            faucet[3],
        ]));

        // 4. Send winning bid to creator via P2ID
        let creator_prefix = config[0];
        let creator_suffix = config[1];
        create_p2id_refund(serial_num, winning_asset, creator_suffix, creator_prefix);

        // 5. Clear state to mark auction as finalized
        self.highest_bid.write(Word::from([felt!(0), felt!(0), felt!(0), felt!(0)]));
    }
}
