use soroban_sdk::{
    Address, Bytes, BytesN, Env, String, TryIntoVal, contract, contractclient, contracterror, contractevent, contractimpl, contracttype, token,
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
pub enum Error {
    ContractConfigInvalid = 1000,
}

#[contracttype]
pub enum StablBridgeKeys {
    TokenMintMessenger,
}

#[contract]
pub struct StablBridge;

impl StablBridge {
    pub fn __constructor(e: &Env, tmm: Address) {
        e.storage().instance().set(
            &StablBridgeKeys::TokenMintMessenger,
            &tmm,
        );
    }

    pub fn bridge(e: &Env, sender: Address) {
        // let tmm_address: Result<Address, Error> = e.storage().instance().get(
        //     &StablBridgeKeys::TokenMintMessenger).ok_or(Error::ContractConfigInvalid);
        // let tmm_client = TmmClient::new(e, &tmm_address?);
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