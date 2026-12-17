use soroban_sdk::{
    Address, Bytes, BytesN, Env, String, TryIntoVal, contract, contractclient, contracterror, contractevent, contractimpl, contracttype, token, panic_with_error,
};


#[contractclient(name = "TmmClient")]
pub trait TmmContract {
    fn deposit_for_burn_with_hook(        env: Env,
        caller: Address,
        amount: i128,
        destination_domain: u32,
        mint_recipient: BytesN<32>,
        burn_token: Address,
        destination_caller: BytesN<32>,
        max_fee: i128,
        min_finality_threshold: u32,
        hook_data: Bytes,);
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BridgeError {
    ContractConfigInvalid = 1000,
}

#[contracttype]
pub enum StablBridgeKeys {
    StablBridgeData,
}

#[contracttype]
pub struct StablBridgeData {
    pub token_mint_messenger: Address,
    pub token: Address
}

#[contract]
pub struct StablBridge;

impl StablBridge {
    pub fn __constructor(e: &Env, tmm: Address, token: Address) {
        e.storage().instance().set(
            &StablBridgeKeys::StablBridgeData,
            &StablBridgeData{token_mint_messenger: tmm, token: token,},
        );
    }

    pub fn bridge(e: &Env, caller: Address, amount: i128, destination_domain: u32, mint_recipient: BytesN<32>, max_fee: i128,) {
        caller.require_auth();
       let bridge_data: StablBridgeData = e.storage().instance().get(
        &StablBridgeKeys::StablBridgeData).unwrap_or_else(|| panic_with_error!(e, BridgeError::ContractConfigInvalid));

        let tmm_client = TmmClient::new(e, &bridge_data.token_mint_messenger);
        let destination_caller = BytesN::from_array(e, &[0u8; 32]);
        // tmm_client.deposit_for_burn_with_hook(
        //     &caller,
        //     &amount,
        //     &destination_domain,
        //     &mint_recipient,
        //     &burn_token,
        //     &destination_caller,
        //     &max_fee,
        //     &min_finality_threshold,
        //     &hook_data,
        // );
    }
}