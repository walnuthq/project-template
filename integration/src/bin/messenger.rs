use anyhow::{bail, Result};
use integration::messenger::{
    init_profile, list_messages, parse_account_id, parse_network_mode, print_messages,
    reply_to_message, send_message,
};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        print_usage();
        bail!("missing command");
    }

    let command = args.remove(0);
    match command.as_str() {
        "profile" => handle_profile(args).await,
        "send" => handle_send(args).await,
        "list" => handle_list(args).await,
        "reply" => handle_reply(args).await,
        _ => {
            print_usage();
            bail!("unknown command: {command}");
        }
    }
}

async fn handle_profile(args: Vec<String>) -> Result<()> {
    if args.first().map(String::as_str) != Some("init") {
        bail!("usage: messenger profile init --name <profile> [--network testnet|local]");
    }

    let name = required_flag(&args[1..], "--name")?;
    let network = parse_network_mode(optional_flag(&args[1..], "--network"))?;
    let account_id = init_profile(&name, network).await?;
    println!("profile={name} account_id={}", account_id.to_hex());
    Ok(())
}

async fn handle_send(args: Vec<String>) -> Result<()> {
    let profile = required_flag(&args, "--profile")?;
    let recipient = parse_account_id(&required_flag(&args, "--to")?)?;
    let body = required_flag(&args, "--body")?;
    let network = parse_network_mode(optional_flag(&args, "--network"))?;

    let record = send_message(&profile, network, recipient, &body, None, None).await?;
    println!("sent message_id={} thread={}", record.message_id, record.thread_id);
    Ok(())
}

async fn handle_list(args: Vec<String>) -> Result<()> {
    let profile = required_flag(&args, "--profile")?;
    let network = parse_network_mode(optional_flag(&args, "--network"))?;
    let peer = optional_flag(&args, "--peer");
    let thread = optional_flag(&args, "--thread");

    let messages = list_messages(&profile, network, peer, thread).await?;
    print_messages(&messages);
    Ok(())
}

async fn handle_reply(args: Vec<String>) -> Result<()> {
    let profile = required_flag(&args, "--profile")?;
    let message = required_flag(&args, "--message")?;
    let body = required_flag(&args, "--body")?;
    let network = parse_network_mode(optional_flag(&args, "--network"))?;

    let record = reply_to_message(&profile, network, &message, &body).await?;
    println!("sent reply_id={} thread={}", record.message_id, record.thread_id);
    Ok(())
}

fn optional_flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn print_usage() {
    println!("messenger profile init --name <profile> [--network testnet|local]");
    println!("messenger send --profile <profile> --to <account-id> --body <text> [--network ...]");
    println!("messenger list --profile <profile> [--peer <account-id>] [--thread <thread-id>] [--network ...]");
    println!("messenger reply --profile <profile> --message <message-id-prefix> --body <text> [--network ...]");
}

fn required_flag(args: &[String], flag: &str) -> Result<String> {
    optional_flag(args, flag)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("missing required flag: {flag}"))
}
