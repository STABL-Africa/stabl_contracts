use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, panic_with_error, token,
    Address, Bytes, BytesN, Env,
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
    ContractConfigInvalid = 1000,
    InvalidExpiry = 1001,
    InvalidAmount = 1002,
    InvalidMaxFee = 1003,
}

#[contracttype]
pub enum StablBridgeKeys {
    StablBridgeData = 1,
    ForwardHook = 2,
}

#[contracttype]
pub struct StablBridgeData(pub Address, pub Address);

#[contract]
pub struct StablBridge;

#[contractimpl]
impl StablBridge {
    const FORWARD_HOOK: [u8; 32] = {
        let mut data = [0u8; 32];
        data.split_at_mut(12).0.copy_from_slice(b"cctp-forward");
        data
    };

    const MIN_FINALITY_THRESHOLD: u32 = 1000;

    pub fn __constructor(e: &Env, tmm: Address, token: Address) {
        e.storage().instance().set(
            &StablBridgeKeys::StablBridgeData,
            &StablBridgeData(tmm, token),
        );
    }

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

        if max_fee % 10 != 0 || max_fee <= 0 || max_fee >= amount {
            panic_with_error!(e, BridgeError::InvalidMaxFee);
        }

        if amount <= 0 || amount % 10 != 0  {
            panic_with_error!(e, BridgeError::InvalidAmount);
        }

        let StablBridgeData(tmm, burn_token) = e
            .storage()
            .instance()
            .get(&StablBridgeKeys::StablBridgeData)
            .unwrap_or_else(|| panic_with_error!(e, BridgeError::ContractConfigInvalid));

        let tmm_client = TmmClient::new(e, &tmm);
        let destination_caller = BytesN::from_array(e, &[0u8; 32]);
        let hook_data = Bytes::from_slice(e, &Self::FORWARD_HOOK);

        token::Client::new(e, &burn_token).approve(&caller, &tmm, &amount, &expiry_ledger);

        tmm_client.deposit_for_burn_with_hook(
            &caller,
            &amount,
            &destination_domain,
            &mint_recipient,
            &burn_token,
            &destination_caller,
            &max_fee,
            &Self::MIN_FINALITY_THRESHOLD,
            &hook_data,
        );
    }
}
