#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;
use alloc::vec;

use miden::*;

#[component]
struct AuctionContract {
    #[storage(description = "current highest bid amount")]
    highest_bid: Value,
    #[storage(description = "account id of highest bidder")]
    highest_bidder: Value,
    #[storage(description = "block number when auction ends")]
    auction_end_block: Value,
    #[storage(description = "account id of auction creator")]
    auction_owner: Value,
    #[storage(description = "whether auction is settled")]
    is_settled: Value,
    #[storage(description = "faucet id for bid tokens")]
    bid_faucet_id: Value,
    #[storage(description = "faucet id for prize tokens")]
    auctioned_faucet_id: Value,
    #[storage(description = "prize token amount")]
    auctioned_amount: Value,
    #[storage(description = "MAST root of P2ID note script")]
    p2id_script_root: Value,
}

/// Compute NoteTag matching NoteTag::with_account_target() for Public/Private accounts.
/// Uses 14-bit tag length (DEFAULT_LOCAL_ACCOUNT_TARGET_TAG_LENGTH).
fn compute_note_tag(account_prefix: Felt) -> Tag {
    let prefix_u64 = account_prefix.as_u64();
    let high_bits = (prefix_u64 >> 34) as u32;
    let tag_val = (high_bits & 0xFFFF0000u32) as u64;
    Tag::from(Felt::new(tag_val).unwrap())
}

#[component]
impl AuctionContract {
    /// Receive an asset into the account vault. Must be called from note scripts
    /// since native_account::add_asset cannot be called directly from note context.
    pub fn receive_asset(&mut self, a0: Felt, a1: Felt, a2: Felt, a3: Felt) {
        let asset = Asset {
            inner: Word::new([a0, a1, a2, a3]),
        };
        native_account::add_asset(asset);
    }

    pub fn get_highest_bid(&self) -> Felt {
        let w: Word = self.highest_bid.read();
        w[0]
    }

    pub fn get_highest_bidder_prefix(&self) -> Felt {
        let w: Word = self.highest_bidder.read();
        w[0]
    }

    pub fn get_highest_bidder_suffix(&self) -> Felt {
        let w: Word = self.highest_bidder.read();
        w[1]
    }

    pub fn get_auction_end_block(&self) -> Felt {
        let w: Word = self.auction_end_block.read();
        w[0]
    }

    pub fn get_is_settled(&self) -> Felt {
        let w: Word = self.is_settled.read();
        w[0]
    }

    pub fn place_bid(&mut self, bid_amount: Felt, bidder_prefix: Felt, bidder_suffix: Felt) {
        // Assert auction not settled
        let settled: Word = self.is_settled.read();
        assert_eq(settled[0], felt!(0));

        // Assert auction still active (current block < end block)
        let current_block = tx::get_block_number();
        let end_block_word: Word = self.auction_end_block.read();
        let end_block = end_block_word[0];
        assert!(current_block.as_u64() < end_block.as_u64());

        // Assert bid is higher than current highest
        let highest_word: Word = self.highest_bid.read();
        let current_highest = highest_word[0];
        assert!(bid_amount.as_u64() > current_highest.as_u64());

        // Refund previous bidder if exists
        if current_highest.as_u64() > 0 {
            let prev_bidder: Word = self.highest_bidder.read();
            let bid_faucet: Word = self.bid_faucet_id.read();

            // Build refund asset: [amount, 0, faucet_suffix, faucet_prefix]
            let refund_asset = Asset {
                inner: Word::new([current_highest, felt!(0), bid_faucet[1], bid_faucet[0]]),
            };

            // Create P2ID refund note to previous bidder
            let serial_num = Word::from_u64_unchecked(1, 0, 0, 0);
            let root_word: Word = self.p2id_script_root.read();
            let script_root = Digest::from_word(root_word);
            let inputs = vec![prev_bidder[1], prev_bidder[0]]; // [suffix, prefix]
            let recipient = Recipient::compute(serial_num, script_root, inputs);
            let tag = compute_note_tag(prev_bidder[0]);
            let note_type = NoteType::from(felt!(2)); // public
            let note_idx = output_note::create(tag, note_type, recipient);
            native_account::remove_asset(refund_asset.clone());
            output_note::add_asset(refund_asset, note_idx);
        }

        // Update highest bid and bidder
        self.highest_bid
            .write(Word::new([bid_amount, felt!(0), felt!(0), felt!(0)]));
        self.highest_bidder
            .write(Word::new([bidder_prefix, bidder_suffix, felt!(0), felt!(0)]));
    }

    pub fn settle_auction(&mut self) {
        // Assert not settled
        let settled: Word = self.is_settled.read();
        assert_eq(settled[0], felt!(0));

        // Assert auction has ended
        let current_block = tx::get_block_number();
        let end_block_word: Word = self.auction_end_block.read();
        let end_block = end_block_word[0];
        assert!(current_block.as_u64() >= end_block.as_u64());

        let highest_word: Word = self.highest_bid.read();
        let highest_bid = highest_word[0];
        let root_word: Word = self.p2id_script_root.read();
        let note_type = NoteType::from(felt!(2)); // public

        if highest_bid.as_u64() > 0 {
            // Has bids: transfer winning bid to owner, prize to winner
            let winner: Word = self.highest_bidder.read();
            let owner: Word = self.auction_owner.read();
            let bid_faucet: Word = self.bid_faucet_id.read();
            let prize_faucet: Word = self.auctioned_faucet_id.read();
            let prize_amount_word: Word = self.auctioned_amount.read();
            let prize_amount = prize_amount_word[0];

            // Send winning bid to auction owner
            let bid_asset = Asset {
                inner: Word::new([highest_bid, felt!(0), bid_faucet[1], bid_faucet[0]]),
            };
            let serial1 = Word::from_u64_unchecked(2, 0, 0, 0);
            let script_root1 = Digest::from_word(root_word);
            let inputs1 = vec![owner[1], owner[0]]; // [suffix, prefix]
            let recipient1 = Recipient::compute(serial1, script_root1, inputs1);
            let owner_tag = compute_note_tag(owner[0]);
            let note_idx1 = output_note::create(owner_tag, note_type, recipient1);
            native_account::remove_asset(bid_asset.clone());
            output_note::add_asset(bid_asset, note_idx1);

            // Send prize to winner
            let prize_asset = Asset {
                inner: Word::new([prize_amount, felt!(0), prize_faucet[1], prize_faucet[0]]),
            };
            let serial2 = Word::from_u64_unchecked(3, 0, 0, 0);
            let script_root2 = Digest::from_word(root_word);
            let inputs2 = vec![winner[1], winner[0]]; // [suffix, prefix]
            let recipient2 = Recipient::compute(serial2, script_root2, inputs2);
            let winner_tag = compute_note_tag(winner[0]);
            let note_idx2 = output_note::create(winner_tag, note_type, recipient2);
            native_account::remove_asset(prize_asset.clone());
            output_note::add_asset(prize_asset, note_idx2);
        } else {
            // No bids: return prize to owner
            let owner: Word = self.auction_owner.read();
            let prize_faucet: Word = self.auctioned_faucet_id.read();
            let prize_amount_word: Word = self.auctioned_amount.read();
            let prize_amount = prize_amount_word[0];

            let prize_asset = Asset {
                inner: Word::new([prize_amount, felt!(0), prize_faucet[1], prize_faucet[0]]),
            };
            let serial = Word::from_u64_unchecked(4, 0, 0, 0);
            let script_root = Digest::from_word(root_word);
            let inputs = vec![owner[1], owner[0]];
            let recipient = Recipient::compute(serial, script_root, inputs);
            let owner_tag = compute_note_tag(owner[0]);
            let note_idx = output_note::create(owner_tag, note_type, recipient);
            native_account::remove_asset(prize_asset.clone());
            output_note::add_asset(prize_asset, note_idx);
        }

        // Mark as settled
        self.is_settled
            .write(Word::new([felt!(1), felt!(0), felt!(0), felt!(0)]));
    }
}
