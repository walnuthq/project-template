use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{anyhow, bail, Context, Result};
use miden_client::{
    account::AccountId,
    crypto::FeltRng,
    keystore::FilesystemKeyStore,
    note::{NoteTag, NoteType},
    store::{InputNoteRecord, NoteFilter},
    transaction::{OutputNote, TransactionRequestBuilder},
    Client, Felt, Word, ZERO,
};

use crate::helpers::{
    build_project_in_dir, create_basic_wallet_account, create_note_from_package,
    setup_client_for_paths, AccountCreationConfig, ClientSetup, NoteCreationConfig,
};

const VERSION: u64 = 1;
const MESSAGE_KIND_ROOT: u64 = 0;
const MESSAGE_KIND_REPLY: u64 = 1;
const MESSENGER_TAG: u32 = 404;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkMode {
    Testnet,
    Local,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageKind {
    Root,
    Reply,
}

impl MessageKind {
    fn as_felt(self) -> Felt {
        match self {
            Self::Root => Felt::new(MESSAGE_KIND_ROOT),
            Self::Reply => Felt::new(MESSAGE_KIND_REPLY),
        }
    }

    fn from_felt(value: Felt) -> Result<Self> {
        match value.as_int() {
            MESSAGE_KIND_ROOT => Ok(Self::Root),
            MESSAGE_KIND_REPLY => Ok(Self::Reply),
            other => bail!("unsupported messenger message kind: {other}"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessagePayload {
    pub kind: MessageKind,
    pub thread_id: Word,
    pub parent_message_id: Word,
    pub recipient_suffix: Felt,
    pub recipient_prefix: Felt,
    pub body: String,
}

impl MessagePayload {
    pub fn new_root(recipient: AccountId, body: impl Into<String>, thread_id: Word) -> Result<Self> {
        let (recipient_suffix, recipient_prefix) = account_id_parts(&recipient)?;
        Ok(Self {
            kind: MessageKind::Root,
            thread_id,
            parent_message_id: zero_word(),
            recipient_suffix,
            recipient_prefix,
            body: body.into(),
        })
    }

    pub fn new_reply(
        recipient: AccountId,
        body: impl Into<String>,
        thread_id: Word,
        parent_message_id: Word,
    ) -> Result<Self> {
        let (recipient_suffix, recipient_prefix) = account_id_parts(&recipient)?;
        Ok(Self {
            kind: MessageKind::Reply,
            thread_id,
            parent_message_id,
            recipient_suffix,
            recipient_prefix,
            body: body.into(),
        })
    }

    pub fn encode(&self) -> Vec<Felt> {
        let mut encoded = Vec::with_capacity(13 + self.body.len());
        encoded.push(Felt::new(VERSION));
        encoded.push(self.kind.as_felt());
        encoded.extend(word_to_vec(self.thread_id));
        encoded.extend(word_to_vec(self.parent_message_id));
        encoded.push(self.recipient_suffix);
        encoded.push(self.recipient_prefix);
        encoded.push(Felt::new(self.body.len() as u64));
        encoded.extend(self.body.as_bytes().iter().map(|byte| Felt::new(u64::from(*byte))));
        encoded
    }

    pub fn decode(inputs: &[Felt]) -> Result<Self> {
        if inputs.len() < 13 {
            bail!("messenger payload too short");
        }

        let version = inputs[0].as_int();
        if version != VERSION {
            bail!("unsupported messenger payload version: {version}");
        }

        let body_len = inputs[12].as_int() as usize;
        if inputs.len() != 13 + body_len {
            bail!("messenger payload body length mismatch");
        }

        let body_bytes = inputs[13..]
            .iter()
            .map(|felt| {
                let value = felt.as_int();
                u8::try_from(value).map_err(|_| anyhow!("message byte out of range: {value}"))
            })
            .collect::<Result<Vec<_>>>()?;

        let body = String::from_utf8(body_bytes).context("message body is not valid UTF-8")?;

        Ok(Self {
            kind: MessageKind::from_felt(inputs[1])?,
            thread_id: word_from_slice(&inputs[2..6])?,
            parent_message_id: word_from_slice(&inputs[6..10])?,
            recipient_suffix: inputs[10],
            recipient_prefix: inputs[11],
            body,
        })
    }

    fn matches_recipient(&self, account_id: &AccountId) -> Result<bool> {
        let (suffix, prefix) = account_id_parts(account_id)?;
        Ok(self.recipient_suffix == suffix && self.recipient_prefix == prefix)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MessageDirection {
    Sent,
    Received,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageRecord {
    pub message_id: String,
    pub thread_id: String,
    pub parent_message_id: Option<String>,
    pub from: String,
    pub to: String,
    pub body: String,
    pub direction: MessageDirection,
    pub observed_at: u64,
}

impl MessageRecord {
    fn to_log_line(&self) -> String {
        let direction = match self.direction {
            MessageDirection::Sent => "sent",
            MessageDirection::Received => "received",
        };

        format!(
            "{direction}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.observed_at,
            self.message_id,
            self.thread_id,
            self.parent_message_id.clone().unwrap_or_default(),
            self.from,
            self.to,
            hex_encode(self.body.as_bytes()),
        )
    }

    fn from_log_line(line: &str) -> Result<Self> {
        let parts = line.split('\t').collect::<Vec<_>>();
        if parts.len() != 8 {
            bail!("invalid messenger journal line");
        }

        let direction = match parts[0] {
            "sent" => MessageDirection::Sent,
            "received" => MessageDirection::Received,
            other => bail!("invalid direction: {other}"),
        };

        Ok(Self {
            direction,
            observed_at: parts[1]
                .parse::<u64>()
                .context("invalid observed_at in messenger journal")?,
            message_id: parts[2].to_string(),
            thread_id: parts[3].to_string(),
            parent_message_id: if parts[4].is_empty() {
                None
            } else {
                Some(parts[4].to_string())
            },
            from: parts[5].to_string(),
            to: parts[6].to_string(),
            body: String::from_utf8(hex_decode(parts[7])?)
                .context("invalid UTF-8 body in messenger journal")?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    name: String,
    root: PathBuf,
}

impl Profile {
    pub fn load(name: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(".messenger")
            .join(name);
        Self {
            name: name.to_string(),
            root,
        }
    }

    pub fn ensure_dir(&self) -> Result<()> {
        fs::create_dir_all(&self.root).context("failed to create profile directory")
    }

    fn keystore_path(&self) -> PathBuf {
        self.root.join("keystore")
    }

    fn store_path(&self, network: NetworkMode) -> PathBuf {
        match network {
            NetworkMode::Testnet => self.root.join("store.sqlite3"),
            NetworkMode::Local => self.root.join("local-store.sqlite3"),
        }
    }

    fn account_id_path(&self) -> PathBuf {
        self.root.join("account_id.txt")
    }

    fn sent_log_path(&self) -> PathBuf {
        self.root.join("sent.log")
    }

    fn inbox_log_path(&self) -> PathBuf {
        self.root.join("inbox.log")
    }

    pub fn account_id(&self) -> Result<AccountId> {
        let raw = fs::read_to_string(self.account_id_path())
            .with_context(|| format!("profile `{}` is not initialized", self.name))?;
        parse_account_id(raw.trim())
    }

    fn write_account_id(&self, account_id: &AccountId) -> Result<()> {
        fs::write(self.account_id_path(), account_id.to_hex())
            .context("failed to write profile account id")
    }

    fn append_record(&self, record: &MessageRecord) -> Result<()> {
        let path = match record.direction {
            MessageDirection::Sent => self.sent_log_path(),
            MessageDirection::Received => self.inbox_log_path(),
        };
        append_line(&path, &record.to_log_line())
    }

    fn read_records(&self, direction: MessageDirection) -> Result<Vec<MessageRecord>> {
        let path = match direction {
            MessageDirection::Sent => self.sent_log_path(),
            MessageDirection::Received => self.inbox_log_path(),
        };

        read_lines(&path)?
            .into_iter()
            .map(|line| MessageRecord::from_log_line(&line))
            .collect()
    }
}

pub struct ProfileClient {
    pub profile: Profile,
    pub client: Client<FilesystemKeyStore>,
    pub keystore: Arc<FilesystemKeyStore>,
}

impl ProfileClient {
    pub async fn load(name: &str, network: NetworkMode) -> Result<Self> {
        let profile = Profile::load(name);
        profile.ensure_dir()?;
        let ClientSetup { client, keystore } = setup_client_for_paths(
            network_endpoint(network),
            profile.keystore_path(),
            profile.store_path(network),
        )
        .await?;

        Ok(Self {
            profile,
            client,
            keystore,
        })
    }

    pub async fn ensure_tag_tracking(&mut self) -> Result<()> {
        let target = messenger_tag();
        let tracked = self.client.get_note_tags().await?;
        if tracked.iter().any(|record| record.tag == target) {
            return Ok(());
        }

        self.client
            .add_note_tag(target)
            .await
            .context("failed to track messenger note tag")?;
        Ok(())
    }
}

pub async fn init_profile(name: &str, network: NetworkMode) -> Result<AccountId> {
    let mut profile_client = ProfileClient::load(name, network).await?;
    profile_client.ensure_tag_tracking().await?;

    if profile_client.profile.account_id_path().exists() {
        return profile_client.profile.account_id();
    }

    let account = create_basic_wallet_account(
        &mut profile_client.client,
        profile_client.keystore.clone(),
        AccountCreationConfig::default(),
    )
    .await
    .context("failed to create messenger wallet account")?;

    profile_client.profile.write_account_id(&account.id())?;
    Ok(account.id())
}

pub async fn sync_profile(name: &str, network: NetworkMode) -> Result<Vec<MessageRecord>> {
    let mut profile_client = ProfileClient::load(name, network).await?;
    profile_client.ensure_tag_tracking().await?;
    profile_client
        .client
        .sync_state()
        .await
        .context("failed to sync messenger profile")?;

    let local_account = profile_client.profile.account_id()?;
    let existing_ids = profile_client
        .profile
        .read_records(MessageDirection::Received)?
        .into_iter()
        .map(|record| record.message_id)
        .collect::<BTreeSet<_>>();

    let input_notes = profile_client
        .client
        .get_input_notes(NoteFilter::All)
        .await
        .context("failed to fetch tracked input notes")?;

    let mut imported = Vec::new();
    for note_record in input_notes {
        let message_id = note_record.id().to_hex();
        if existing_ids.contains(&message_id) {
            continue;
        }

        let metadata = note_record
            .metadata()
            .ok_or_else(|| anyhow!("messenger note missing metadata"))?;
        if metadata.tag() != messenger_tag() {
            continue;
        }

        let payload = decode_record_payload(&note_record)?;
        if !payload.matches_recipient(&local_account)? {
            continue;
        }

        let record = MessageRecord {
            message_id,
            thread_id: format_word(payload.thread_id),
            parent_message_id: if payload.parent_message_id == zero_word() {
                None
            } else {
                Some(format_word(payload.parent_message_id))
            },
            from: metadata.sender().to_hex(),
            to: local_account.to_hex(),
            body: payload.body,
            direction: MessageDirection::Received,
            observed_at: current_unix_timestamp(),
        };

        profile_client.profile.append_record(&record)?;
        imported.push(record);
    }

    Ok(imported)
}

pub async fn send_message(
    profile_name: &str,
    network: NetworkMode,
    recipient: AccountId,
    body: &str,
    thread_id: Option<Word>,
    parent_message_id: Option<Word>,
) -> Result<MessageRecord> {
    let mut profile_client = ProfileClient::load(profile_name, network).await?;
    profile_client.ensure_tag_tracking().await?;
    profile_client
        .client
        .sync_state()
        .await
        .context("failed to sync sender profile before sending")?;

    let sender_id = profile_client.profile.account_id()?;
    let thread_id = thread_id.unwrap_or_else(|| profile_client.client.rng().draw_word());
    let payload = if let Some(parent) = parent_message_id {
        MessagePayload::new_reply(recipient, body, thread_id, parent)
    } else {
        MessagePayload::new_root(recipient, body, thread_id)
    }?;

    let note_package = Arc::new(
        build_project_in_dir(messenger_contract_dir().as_path(), true)
        .context("failed to build messenger note package")?,
    );

    let note = create_note_from_package(
        &mut profile_client.client,
        note_package,
        sender_id,
        NoteCreationConfig {
            note_type: NoteType::Public,
            tag: messenger_tag(),
            inputs: payload.encode(),
            ..Default::default()
        },
    )
    .context("failed to create messenger note")?;

    let request = TransactionRequestBuilder::new()
        .own_output_notes(vec![OutputNote::Full(note.clone())])
        .build()
        .context("failed to build messenger note transaction request")?;

    profile_client
        .client
        .submit_new_transaction(sender_id, request)
        .await
        .context("failed to submit messenger transaction")?;

    profile_client
        .client
        .sync_state()
        .await
        .context("failed to sync sender profile after sending")?;

    let record = MessageRecord {
        message_id: note.id().to_hex(),
        thread_id: format_word(thread_id),
        parent_message_id: if payload.parent_message_id == zero_word() {
            None
        } else {
            Some(format_word(payload.parent_message_id))
        },
        from: sender_id.to_hex(),
        to: recipient.to_hex(),
        body: payload.body,
        direction: MessageDirection::Sent,
        observed_at: current_unix_timestamp(),
    };

    profile_client.profile.append_record(&record)?;
    Ok(record)
}

pub async fn list_messages(
    profile_name: &str,
    network: NetworkMode,
    peer: Option<&str>,
    thread: Option<&str>,
) -> Result<Vec<MessageRecord>> {
    sync_profile(profile_name, network).await?;
    let profile = Profile::load(profile_name);

    let mut records = profile.read_records(MessageDirection::Sent)?;
    records.extend(profile.read_records(MessageDirection::Received)?);

    if let Some(peer_filter) = peer {
        records.retain(|record| record.from == peer_filter || record.to == peer_filter);
    }

    if let Some(thread_filter) = thread {
        records.retain(|record| record.thread_id == thread_filter);
    }

    records.sort_by(|left, right| right.observed_at.cmp(&left.observed_at));
    Ok(records)
}

pub async fn reply_to_message(
    profile_name: &str,
    network: NetworkMode,
    message_id_prefix: &str,
    body: &str,
) -> Result<MessageRecord> {
    let profile_account = Profile::load(profile_name).account_id()?;
    let messages = list_messages(profile_name, network, None, None).await?;

    let original = messages
        .into_iter()
        .find(|record| record.message_id.starts_with(message_id_prefix))
        .ok_or_else(|| anyhow!("message `{message_id_prefix}` not found"))?;

    let recipient = if original.from == profile_account.to_hex() {
        parse_account_id(&original.to)?
    } else {
        parse_account_id(&original.from)?
    };

    let parent_message_id = parse_word(&original.message_id)?;
    let thread_id = parse_word(&original.thread_id)?;

    send_message(
        profile_name,
        network,
        recipient,
        body,
        Some(thread_id),
        Some(parent_message_id),
    )
    .await
}

pub fn parse_account_id(raw: &str) -> Result<AccountId> {
    AccountId::from_hex(raw).context("invalid account id")
}

pub fn parse_network_mode(raw: Option<&str>) -> Result<NetworkMode> {
    match raw.unwrap_or("testnet") {
        "testnet" => Ok(NetworkMode::Testnet),
        "local" => Ok(NetworkMode::Local),
        other => bail!("unsupported network mode: {other}"),
    }
}

pub fn print_messages(records: &[MessageRecord]) {
    if records.is_empty() {
        println!("No messages found.");
        return;
    }

    for record in records {
        let direction = match record.direction {
            MessageDirection::Sent => "sent",
            MessageDirection::Received => "received",
        };
        println!(
            "[{direction}] id={} thread={} from={} to={} body={}",
            record.message_id,
            record.thread_id,
            record.from,
            record.to,
            record.body
        );
    }
}

fn account_id_parts(account_id: &AccountId) -> Result<(Felt, Felt)> {
    Ok((account_id.suffix(), account_id.prefix().into()))
}

fn append_line(path: &Path, line: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("failed to create messenger journal parent directory")?;
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    writeln!(file, "{line}").with_context(|| format!("failed to append to {}", path.display()))
}

fn read_lines(path: &Path) -> Result<Vec<String>> {
    if !path.exists() {
        return Ok(Vec::new());
    }

    let file = OpenOptions::new()
        .read(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))?;
    let reader = BufReader::new(file);
    reader
        .lines()
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("failed to read {}", path.display()))
}

fn decode_record_payload(note_record: &InputNoteRecord) -> Result<MessagePayload> {
    let details = note_record.details();
    MessagePayload::decode(details.inputs().values())
}

fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn format_word(word: Word) -> String {
    word.iter()
        .map(|felt| felt.as_int().to_string())
        .collect::<Vec<_>>()
        .join(":")
}

fn hex_decode(raw: &str) -> Result<Vec<u8>> {
    if raw.len() % 2 != 0 {
        bail!("hex string has odd length");
    }

    raw.as_bytes()
        .chunks(2)
        .map(|chunk| {
            let pair = std::str::from_utf8(chunk).context("hex contains invalid UTF-8")?;
            u8::from_str_radix(pair, 16).context("invalid hex digit")
        })
        .collect()
}

fn hex_encode(raw: &[u8]) -> String {
    raw.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn messenger_tag() -> NoteTag {
    NoteTag::new(MESSENGER_TAG)
}

fn messenger_contract_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("contracts")
        .join("messenger-note")
}

fn network_endpoint(mode: NetworkMode) -> miden_client::rpc::Endpoint {
    match mode {
        NetworkMode::Testnet => miden_client::rpc::Endpoint::testnet(),
        NetworkMode::Local => miden_client::rpc::Endpoint::new(
            "http".into(),
            "localhost".into(),
            Some(57291),
        ),
    }
}

fn parse_word(raw: &str) -> Result<Word> {
    if raw.contains(':') {
        let felts = raw
            .split(':')
            .map(|part| {
                part.parse::<u64>()
                    .context("invalid word felt")
                    .map(Felt::new)
            })
            .collect::<Result<Vec<_>>>()?;

        if felts.len() != 4 {
            bail!("word must contain four felts");
        }

        return Ok(Word::from([felts[0], felts[1], felts[2], felts[3]]));
    }

    let bytes = hex_decode(raw.trim_start_matches("0x"))?;
    if bytes.len() != 32 {
        bail!("word hex must be 32 bytes");
    }

    let mut felts = [ZERO; 4];
    for (index, chunk) in bytes.chunks(8).enumerate() {
        let number = u64::from_be_bytes(chunk.try_into().expect("chunk length"));
        felts[index] = Felt::new(number);
    }

    Ok(Word::from(felts))
}

fn word_from_slice(values: &[Felt]) -> Result<Word> {
    if values.len() != 4 {
        bail!("word requires exactly four felts");
    }
    Ok(Word::from([values[0], values[1], values[2], values[3]]))
}

fn word_to_vec(word: Word) -> Vec<Felt> {
    word.iter().copied().collect()
}

fn zero_word() -> Word {
    Word::from([ZERO, ZERO, ZERO, ZERO])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_journal_lines() {
        let record = MessageRecord {
            message_id: "0x01".to_string(),
            thread_id: "1:2:3:4".to_string(),
            parent_message_id: Some("0x02".to_string()),
            from: "0xaaa".to_string(),
            to: "0xbbb".to_string(),
            body: "hello world".to_string(),
            direction: MessageDirection::Received,
            observed_at: 123,
        };

        let reparsed = MessageRecord::from_log_line(&record.to_log_line())
            .expect("journal line should round-trip");
        assert_eq!(reparsed, record);
    }
}
