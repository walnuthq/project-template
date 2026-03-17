# RPS Game Contracts

Miden smart contracts for a two-player Rock-Paper-Scissors game using the commitment-reveal pattern.

## Contracts

### `rps-game-account` -- Game State Account

An account component that stores the full game state in a single `StorageMap`. Manages the game lifecycle from commits through reveals to winner determination.

**Storage layout** (map keys `[0,0,0,N]`):

| Key | Description | Values |
|-----|-------------|--------|
| N=1 | Game phase | 0=empty, 1=one\_commit, 2=two\_commits, 3=one\_reveal, 4=complete |
| N=2 | Player 1 ID | `[0, 0, suffix, prefix]` |
| N=3 | Player 2 ID | `[0, 0, suffix, prefix]` |
| N=4 | Player 1 commitment | `[h0, h1, h2, h3]` (RPO hash) |
| N=5 | Player 2 commitment | `[h0, h1, h2, h3]` (RPO hash) |
| N=6 | Player 1 revealed move | `[0, 0, 0, move]` (1=Rock, 2=Paper, 3=Scissors) |
| N=7 | Player 2 revealed move | `[0, 0, 0, move]` |
| N=8 | Winner | `[0, 0, 0, W]` (0=none, 1=P1, 2=P2, 3=draw) |

**Methods:**
- `commit_move(prefix, suffix, commitment)` -- Store a player's hashed move. First caller becomes Player 1, second becomes Player 2. Panics if phase > 1.
- `reveal_move(prefix, suffix, move_val, nonce)` -- Verify `RPO_hash(move, nonce)` matches stored commitment, store the revealed move, and determine the winner on the second reveal.
- `reset_game()` -- Clear all storage slots back to zero.
- `get_game_phase()`, `get_player(slot)`, `get_commitment(slot)`, `get_winner()` -- Read-only accessors.

### `rps-commit-note` -- Commit Note Script

A note script that reads 6 inputs and calls `commit_move` on the game account:

```
inputs: [player_prefix, player_suffix, h0, h1, h2, h3]
```

The sender computes `commitment = RPO_hash(move, nonce)` off-chain and passes the 4 hash felts as note inputs.

### `rps-reveal-note` -- Reveal Note Script

A note script that reads 4 inputs and calls `reveal_move` on the game account:

```
inputs: [player_prefix, player_suffix, move_val, nonce]
```

The game account re-computes the hash on-chain and verifies it against the stored commitment.

## Building

Build each contract individually (from the `project-template/` directory):

```bash
cargo miden build --manifest-path contracts/rps-game-account/Cargo.toml --release
cargo miden build --manifest-path contracts/rps-commit-note/Cargo.toml --release
cargo miden build --manifest-path contracts/rps-reveal-note/Cargo.toml --release
```

Output `.masp` packages are written to each contract's `target/miden/release/` directory.

## Testing

Integration tests validate the full game flow using Miden's `MockChain`:

```bash
# Run all RPS tests
cargo test -p integration --release --test rps_test

# Run a specific test
cargo test -p integration --release --test rps_test test_full_game_player1_wins
```

**Test cases:**
- `test_full_game_player1_wins` -- Full 4-step game flow: P1 commits Rock, P2 commits Scissors, both reveal, P1 wins.
- `test_draw` -- Both players pick Rock, result is a draw.
- `test_invalid_reveal_panics` -- Reveal with a different move than committed causes transaction failure (hash mismatch).
- `test_reset_game` -- Verifies that state changes correctly after a commit.

## Deploying to Testnet

### 1. Start a local node (optional, for local testing)

```bash
miden-node bundled start --data-directory local-node-data --rpc.url http://0.0.0.0:57291
```

### 2. Deploy the game account

```bash
cargo run --bin deploy_rps --release
```

This binary (`integration/src/bin/deploy_rps.rs`):
1. Builds the `rps-game-account` package
2. Creates an account with `AccountStorageMode::Network` and initial empty storage (keys 1-8 zeroed)
3. Syncs with the network

The output will show the deployed account's hex ID. Copy it into `frontend-template/src/config.ts` as `RPS_GAME_ADDRESS`.

### 3. Play via CLI

Play a full game from the command line without the frontend:

```bash
cargo run --bin play_rps --release -- <game_account_hex> <p1_move> <p2_move>
```

Moves: `1` = Rock, `2` = Paper, `3` = Scissors

**Example** (Player 1 picks Rock, Player 2 picks Scissors):

```bash
cargo run --bin play_rps --release -- 0x1234abcd 1 3
```

This binary (`integration/src/bin/play_rps.rs`):
1. Creates two temporary wallet accounts (Player 1, Player 2)
2. Computes `RPO_hash(move, nonce)` commitments for each player
3. Submits commit notes for both players (phase 0 → 1 → 2)
4. Submits reveal notes for both players (phase 2 → 3 → 4)
5. Prints the winner based on standard RPS rules

## Game Flow Diagram

```
Player 1                    Game Account                    Player 2
   |                            |                              |
   |-- commit_note(hash(R,42)) -->|                            |
   |                            | phase=1, store P1+hash      |
   |                            |<-- commit_note(hash(S,99)) --|
   |                            | phase=2, store P2+hash      |
   |                            |                              |
   |-- reveal_note(R, 42) ----->|                              |
   |                            | verify hash, phase=3         |
   |                            |<-- reveal_note(S, 99) -------|
   |                            | verify hash, phase=4         |
   |                            | Rock beats Scissors          |
   |                            | winner=1 (Player 1)          |
```

## Adding New Contracts

To scaffold a new contract crate:

```bash
miden cargo-miden new --account contracts/my-account
```

## Project Structure

```
project-template/
├── contracts/
│   ├── rps-game-account/        # Game state account component
│   │   ├── Cargo.toml
│   │   └── src/lib.rs
│   ├── rps-commit-note/         # Commit move note script
│   │   ├── Cargo.toml
│   │   └── src/lib.rs
│   ├── rps-reveal-note/         # Reveal move note script
│   │   ├── Cargo.toml
│   │   └── src/lib.rs
│   ├── counter-account/         # Example: Counter account (template demo)
│   └── increment-note/          # Example: Increment note (template demo)
├── integration/
│   ├── tests/
│   │   ├── rps_test.rs          # RPS integration tests
│   │   └── counter_test.rs      # Counter demo tests
│   ├── src/
│   │   ├── helpers.rs           # Test/deployment helper functions
│   │   ├── lib.rs
│   │   └── bin/
│   │       ├── deploy_rps.rs    # Deploy game account to testnet
│   │       └── play_rps.rs      # Play a full game via CLI
│   └── Cargo.toml
├── Cargo.toml                   # Workspace root
└── rust-toolchain.toml
```
