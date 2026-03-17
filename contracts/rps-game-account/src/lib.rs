#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;
use alloc::vec;

use miden::{component, felt, Digest, Felt, StorageMap, StorageMapAccess, Word, hash_elements};

// Storage map keys: [0,0,0,N]
// N=1: phase (0=empty,1=one_commit,2=two_commits,3=one_reveal,4=complete)
// N=2: player 1 account ID [0,0,suffix,prefix]
// N=3: player 2 account ID [0,0,suffix,prefix]
// N=4: player 1 commit hash [h0,h1,h2,h3]
// N=5: player 2 commit hash [h0,h1,h2,h3]
// N=6: player 1 revealed move [0,0,0,move] (1=Rock,2=Paper,3=Scissors)
// N=7: player 2 revealed move [0,0,0,move]
// N=8: winner [0,0,0,W] (0=none,1=p1,2=p2,3=draw)

fn key(n: u64) -> Word {
    Word::from_u64_unchecked(0, 0, 0, n)
}

#[component]
struct RpsGameAccount {
    #[storage(description = "RPS game state storage map")]
    game_map: StorageMap,
}

#[component]
impl RpsGameAccount {
    pub fn get_game_phase(&self) -> Felt {
        self.game_map.get(&key(1))
    }

    pub fn get_player(&self, slot: Felt) -> Word {
        self.game_map.get(&key(slot.as_u64()))
    }

    pub fn get_commitment(&self, slot: Felt) -> Word {
        self.game_map.get(&key(slot.as_u64()))
    }

    pub fn get_winner(&self) -> Felt {
        self.game_map.get(&key(8))
    }

    pub fn commit_move(
        &mut self,
        player_id_prefix: Felt,
        player_id_suffix: Felt,
        commitment: Word,
    ) {
        let phase: Felt = self.game_map.get(&key(1));
        let phase_val = phase.as_u64();

        if phase_val == 0 {
            // First commit: store player 1
            let player_word = Word::from([felt!(0), felt!(0), player_id_suffix, player_id_prefix]);
            self.game_map.set(key(2), player_word);
            let _: Word = self.game_map.set(key(4), commitment);
            let _: Felt = self.game_map.set(key(1), felt!(1));
        } else if phase_val == 1 {
            // Second commit: store player 2
            let player_word = Word::from([felt!(0), felt!(0), player_id_suffix, player_id_prefix]);
            self.game_map.set(key(3), player_word);
            let _: Word = self.game_map.set(key(5), commitment);
            let _: Felt = self.game_map.set(key(1), felt!(2));
        } else {
            panic!();
        }
    }

    pub fn reveal_move(
        &mut self,
        player_id_prefix: Felt,
        player_id_suffix: Felt,
        move_val: Felt,
        nonce: Felt,
    ) {
        let phase: Felt = self.game_map.get(&key(1));
        let phase_val = phase.as_u64();

        // Must be in two_commits(2) or one_reveal(3) phase
        if phase_val != 2 && phase_val != 3 {
            panic!();
        }

        // Determine which player is revealing
        let p1: Word = self.game_map.get(&key(2));
        let p2: Word = self.game_map.get(&key(3));

        let player_word = Word::from([felt!(0), felt!(0), player_id_suffix, player_id_prefix]);

        let (commit_slot, move_slot, _player_num) = if p1 == player_word {
            (4u64, 6u64, 1u64)
        } else if p2 == player_word {
            (5u64, 7u64, 2u64)
        } else {
            panic!();
        };

        // Verify hash: hash([move_val, nonce]) must match stored commitment
        let computed_hash: Digest = hash_elements(vec![move_val, nonce]);
        let stored_commitment: Word = self.game_map.get(&key(commit_slot));
        let expected_hash = Digest::from_word(stored_commitment);

        if computed_hash != expected_hash {
            panic!();
        }

        // Store revealed move
        let _: Felt = self.game_map.set(key(move_slot), move_val);

        if phase_val == 2 {
            // First reveal
            let _: Felt = self.game_map.set(key(1), felt!(3));
        } else {
            // Second reveal — determine winner
            let _: Felt = self.game_map.set(key(1), felt!(4));

            let m1: Felt = self.game_map.get(&key(6));
            let m2: Felt = self.game_map.get(&key(7));
            let m1_val = m1.as_u64();
            let m2_val = m2.as_u64();

            let winner = if m1_val == m2_val {
                3u64 // draw
            } else if (m1_val == 1 && m2_val == 3)
                || (m1_val == 2 && m2_val == 1)
                || (m1_val == 3 && m2_val == 2)
            {
                1u64 // player 1 wins
            } else {
                2u64 // player 2 wins
            };

            let _: Felt = self.game_map.set(key(8), Felt::from_u32(winner as u32));
        }
    }

    pub fn reset_game(&mut self) {
        let zero_word = Word::from([felt!(0), felt!(0), felt!(0), felt!(0)]);
        for n in 1..=8u64 {
            let _: Word = self.game_map.set(key(n), zero_word);
        }
    }
}
