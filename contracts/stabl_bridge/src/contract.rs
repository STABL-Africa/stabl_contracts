use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, panic_with_error, token,
    Address, Bytes, BytesN, Env, Vec,
};

#[contractclient(name = "TmmClient")]
pub trait TmmContract {
    fn deposit_for_burn_with_hook(
        env: Env,
        caller: Address,
        amount: i128,
        destination_domain: u32,
        mint_recipient: BytesN<32>,
        burn_token: Address,
        destination_caller: BytesN<32>,
        max_fee: i128,
        min_finality_threshold: u32,
        hook_data: Bytes,
    );
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BridgeError {
    ContractConfigInvalid = 8000,
    InvalidExpiry = 8001,
    InvalidAmount = 8002,
    InvalidMaxFee = 8003,
    InvalidDomain = 8004,
    InvalidRecipient = 8005,
}

#[contracttype]
pub enum StablBridgeKeys {
    StablBridgeData = 1,
    ForwardHook = 2,
}

#[contracttype]
/// `(tmm, token)`: the token messenger, the token it
/// burns, both are `Address` type so order is very important.
pub struct StablBridgeData(pub Address, pub Address,);

const FORWARD_HOOK: [u8; 32] = {
    let mut data = [0u8; 32];
    data.split_at_mut(12).0.copy_from_slice(b"cctp-forward");
    data
};

const MIN_FINALITY_THRESHOLD: u32 = 2000;

// Only supported non EVM Domain
const SOLANA_DOMAIN: u32 = 5;
// Special fee case for ETH as the highest fee chain
const ETH_DOMAIN: u32 = 0;
const ETH_FEE_CAP: i128 = 15_000_000;
// In order: Ethereum, Arbitrum, Solana, Base, Polygon PoS, Unichain, Arc
// https://developers.circle.com/cctp/concepts/supported-chains-and-domains#domain-identifiers
const ALLOWED_DOMAINS: [u32; 7] = [ETH_DOMAIN, 3u32, SOLANA_DOMAIN, 6u32, 7u32, 10u32, 26u32];

const FEE_CAP: i128 = 5_000_000;
#[contract]
pub struct StablBridge;

#[contractimpl]
impl StablBridge {
    /// Intentionally no admin or upgrade, config is fixed at deploy time.
    /// If different tokens and tmms are needed deploy a new instance.
    pub fn __constructor(
        e: &Env,
        tmm: Address,
        token: Address,
    ) {
        e.storage().instance().set(
            &StablBridgeKeys::StablBridgeData,
            &StablBridgeData(tmm, token),
        );
    }

    /// Burn `amount` of the caller's tokens towards `mint_recipient` on
    /// `destination_domain`, relayed by the forwarding service for at most
    /// `max_fee`. The fee is taken out of the minted amount.
    ///
    /// `mint_recipient` is the destination address as 32 bytes. For an EVM
    /// domain that is the 20-byte address left-padded with 12 zero bytes;
    /// anything else is rejected, because the destination keeps only the low
    /// 20 bytes. For Solana it is the recipient's existing token account for
    /// the minted token, not the wallet address. This contract cannot see
    /// Solana state, clients must ensure the token account exists on Solana first.
    pub fn bridge(
        e: &Env,
        caller: Address,
        amount: i128,
        destination_domain: u32,
        mint_recipient: BytesN<32>,
        max_fee: i128,
        expiry_ledger: u32,
    ) {
        caller.require_auth();
        let current_ledger = e.ledger().sequence();
        if expiry_ledger < current_ledger || expiry_ledger > current_ledger + 100 {
            panic_with_error!(e, BridgeError::InvalidExpiry);
        }

        if amount <= 0 || amount % 10 != 0 {
            panic_with_error!(e, BridgeError::InvalidAmount);
        }

        if max_fee % 10 != 0 || max_fee <= 0 || max_fee >= amount {
            panic_with_error!(e, BridgeError::InvalidMaxFee);
        }

        let StablBridgeData(tmm, burn_token) = e
            .storage()
            .instance()
            .get(&StablBridgeKeys::StablBridgeData)
            .unwrap_or_else(|| panic_with_error!(e, BridgeError::ContractConfigInvalid));

        if destination_domain == ETH_DOMAIN && max_fee > ETH_FEE_CAP {
            panic_with_error!(e, BridgeError::InvalidMaxFee);
        }

        if max_fee > FEE_CAP {
            panic_with_error!(e, BridgeError::InvalidMaxFee);
        }

        let domains: Vec<u32> = Vec::from_array(e, ALLOWED_DOMAINS);

        if !domains.contains(destination_domain) {
            panic_with_error!(e, BridgeError::InvalidDomain);
        }

        let recipient = mint_recipient.to_array();
        let is_evm = destination_domain != SOLANA_DOMAIN;
        if recipient == [0u8; 32] || (is_evm && recipient[..12] != [0u8; 12]) {
            panic_with_error!(e, BridgeError::InvalidRecipient);
        }

        let tmm_client = TmmClient::new(e, &tmm);
        let destination_caller = BytesN::from_array(e, &[0u8; 32]);
        let hook_data = Bytes::from_slice(e, &FORWARD_HOOK);

        token::Client::new(e, &burn_token).approve(&caller, &tmm, &amount, &expiry_ledger);

        tmm_client.deposit_for_burn_with_hook(
            &caller,
            &amount,
            &destination_domain,
            &mint_recipient,
            &burn_token,
            &destination_caller,
            &max_fee,
            &MIN_FINALITY_THRESHOLD,
            &hook_data,
        );
    }
}
