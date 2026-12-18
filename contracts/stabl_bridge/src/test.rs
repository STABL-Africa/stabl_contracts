extern crate std;

use crate::contract::{BridgeError, StablBridge, StablBridgeClient, StablBridgeKeys, TmmContract};
use soroban_sdk::{
    contract, contractimpl, panic_with_error, symbol_short,
    testutils::{
        Address as _, AuthorizedInvocation, EnvTestConfig, Ledger, MockAuth, MockAuthInvoke,
    },
    token::{StellarAssetClient, TokenClient},
    Address, Bytes, BytesN, Env, Error, IntoVal,
};

const LEDGER: u32 = 10_000;
const EXPIRY: u32 = 10_050;
const BALANCE: i128 = 30_000_000;
const AMOUNT: i128 = 10_000_000;
const FEE: i128 = 100_000;
const FEE_CAP: i128 = 5_000_000;
const ETH_FEE_CAP: i128 = 15_000_000;
const REJECTED: u32 = 77;

#[contract]
struct Messenger;

#[contractimpl]
impl TmmContract for Messenger {
    fn deposit_for_burn_with_hook(
        env: Env,
        caller: Address,
        amount: i128,
        _destination_domain: u32,
        _mint_recipient: BytesN<32>,
        burn_token: Address,
        _destination_caller: BytesN<32>,
        max_fee: i128,
        _min_finality_threshold: u32,
        _hook_data: Bytes,
    ) {
        caller.require_auth();
        let messenger = env.current_contract_address();
        let token = TokenClient::new(&env, &burn_token);
        assert_eq!(token.allowance(&caller, &messenger), amount);

        // CCTP represents Stellar USDC in six decimals.
        let debit = amount / 10 * 10;
        if debit <= 0 || max_fee < 0 || max_fee / 10 >= debit / 10 {
            panic_with_error!(&env, Error::from_contract_error(REJECTED));
        }
        token.transfer_from(&messenger, &caller, &messenger, &debit);
        token.burn(&messenger, &debit);
        if env.storage().instance().has(&symbol_short!("fail")) {
            panic_with_error!(&env, Error::from_contract_error(REJECTED));
        }
    }
}

struct Setup<'a> {
    env: Env,
    bridge: StablBridgeClient<'a>,
    token: TokenClient<'a>,
    messenger: Address,
    caller: Address,
    amount: i128,
    domain: u32,
    recipient: BytesN<32>,
    fee: i128,
    expiry: u32,
}

impl Setup<'_> {
    fn new() -> Self {
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
            ..Default::default()
        });
        env.ledger().set_sequence_number(LEDGER);
        let asset = env.register_stellar_asset_contract_v2(Address::generate(&env));
        let token = TokenClient::new(&env, &asset.address());
        let caller = Address::generate(&env);
        StellarAssetClient::new(&env, &asset.address())
            .mock_all_auths()
            .mint(&caller, &BALANCE);
        let messenger = env.register(Messenger, ());
        let id = env.register(StablBridge, (messenger.clone(), asset.address()));
        let mut recipient = [0x42; 32];
        recipient[..12].fill(0);
        Self {
            bridge: StablBridgeClient::new(&env, &id),
            token,
            messenger,
            caller,
            amount: AMOUNT,
            domain: 6,
            recipient: BytesN::from_array(&env, &recipient),
            fee: FEE,
            expiry: EXPIRY,
            env,
        }
    }

    fn submit(&self) -> Result<(), Error> {
        match self.bridge.try_bridge(
            &self.caller,
            &self.amount,
            &self.domain,
            &self.recipient,
            &self.fee,
            &self.expiry,
        ) {
            Ok(Ok(())) => Ok(()),
            Err(Ok(error)) => Err(error),
            other => panic!("unexpected bridge result: {other:?}"),
        }
    }

    // Authorize only the exact invocation tree the caller reviewed. The hook,
    // finality and destination caller are independent expectations.
    fn authorize(&self) -> AuthorizedInvocation {
        self.authorize_approval(self.expiry)
    }

    fn authorize_approval(&self, approval_expiry: u32) -> AuthorizedInvocation {
        let e = &self.env;
        let mut hook = [0u8; 32];
        hook[..12].copy_from_slice(b"cctp-forward");
        let root = MockAuthInvoke {
            contract: &self.bridge.address,
            fn_name: "bridge",
            args: (
                &self.caller,
                self.amount,
                self.domain,
                &self.recipient,
                self.fee,
                self.expiry,
            )
                .into_val(e),
            sub_invokes: &[
                MockAuthInvoke {
                    contract: &self.token.address,
                    fn_name: "approve",
                    args: (&self.caller, &self.messenger, self.amount, approval_expiry).into_val(e),
                    sub_invokes: &[],
                },
                MockAuthInvoke {
                    contract: &self.messenger,
                    fn_name: "deposit_for_burn_with_hook",
                    args: (
                        &self.caller,
                        self.amount,
                        self.domain,
                        &self.recipient,
                        &self.token.address,
                        BytesN::from_array(e, &[0; 32]),
                        self.fee,
                        2_000u32,
                        Bytes::from_slice(e, &hook),
                    )
                        .into_val(e),
                    sub_invokes: &[],
                },
            ],
        };
        e.mock_auths(&[MockAuth {
            address: &self.caller,
            invoke: &root,
        }]);
        AuthorizedInvocation::from_xdr(e, &(&root).into())
    }

    fn assert_funds(&self, balance: i128, allowance: i128) {
        assert_eq!(self.token.balance(&self.caller), balance);
        assert_eq!(self.token.balance(&self.bridge.address), 0);
        assert_eq!(self.token.balance(&self.messenger), 0);
        assert_eq!(
            self.token.allowance(&self.caller, &self.messenger),
            allowance
        );
    }

    fn approve(&self, amount: i128, expiry: u32) {
        self.token
            .mock_all_auths()
            .approve(&self.caller, &self.messenger, &amount, &expiry);
    }
}

#[test]
fn one_caller_authorizes_only_the_exact_approval_and_forwarded_burn() {
    let s = Setup::new();
    let expected = s.authorize();
    assert_eq!(s.submit(), Ok(()));
    assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
    s.assert_funds(BALANCE - AMOUNT, 0);
}

#[test]
fn solana_recipient_keeps_all_32_bytes_and_the_standard_hook() {
    let mut s = Setup::new();
    s.domain = 5;
    s.recipient = BytesN::from_array(&s.env, &[0xa5; 32]);
    let expected = s.authorize();
    assert_eq!(s.submit(), Ok(()));
    assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
    s.assert_funds(BALANCE - AMOUNT, 0);
}

#[test]
fn no_caller_authorization_leaves_funds_untouched() {
    let s = Setup::new();
    s.env.set_auths(&[]);
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn changing_the_recipient_after_authorization_fails() {
    let mut s = Setup::new();
    s.authorize();
    let mut other = [0x55; 32];
    other[..12].fill(0);
    s.recipient = BytesN::from_array(&s.env, &other);
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn a_different_approval_expiry_is_not_authorized() {
    let s = Setup::new();
    s.authorize_approval(EXPIRY + 1);
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn changing_the_root_expiry_fails_even_when_the_approval_matches() {
    let mut s = Setup::new();
    s.authorize_approval(EXPIRY + 1);
    s.expiry = EXPIRY + 1;
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn a_successful_burn_replaces_and_consumes_a_previous_allowance() {
    for prior in [AMOUNT / 2, AMOUNT * 2] {
        let s = Setup::new();
        s.approve(prior, EXPIRY + 100);
        s.authorize();
        assert_eq!(s.submit(), Ok(()));
        s.assert_funds(BALANCE - AMOUNT, 0);
    }
}

#[test]
fn an_expired_allowance_does_not_prevent_a_fresh_approval() {
    let s = Setup::new();
    s.env.ledger().set_sequence_number(LEDGER - 2);
    s.approve(AMOUNT, LEDGER - 1);
    s.env.ledger().set_sequence_number(LEDGER);
    s.assert_funds(BALANCE, 0);
    s.authorize();
    assert_eq!(s.submit(), Ok(()));
    s.assert_funds(BALANCE - AMOUNT, 0);
}

#[test]
fn messenger_failure_after_debit_restores_balance_and_prior_allowance() {
    let s = Setup::new();
    s.approve(1230, EXPIRY + 100);
    s.env.as_contract(&s.messenger, || {
        s.env
            .storage()
            .instance()
            .set(&symbol_short!("fail"), &true);
    });
    s.authorize();
    assert_eq!(s.submit(), Err(Error::from_contract_error(REJECTED)));
    s.assert_funds(BALANCE, 1230);
    s.env.ledger().set_sequence_number(EXPIRY + 1);
    s.assert_funds(BALANCE, 1230);
}

#[test]
fn insufficient_balance_rolls_back_the_approval() {
    let mut s = Setup::new();
    s.amount = BALANCE + 10;
    s.authorize();
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn nonpositive_and_subunit_amounts_cannot_leave_an_approval() {
    for (amount, fee) in [(-10, FEE), (0, FEE), (9, 0)] {
        let mut s = Setup::new();
        s.amount = amount;
        s.fee = fee;
        s.authorize();
        assert_eq!(
            s.submit(),
            Err(Error::from_contract_error(
                BridgeError::InvalidAmount as u32
            )),
            "amount {amount}, fee {fee}"
        );
        s.assert_funds(BALANCE, 0);
    }
}

#[test]
fn invalid_max_fee_preserves_the_existing_allowance() {
    for fee in [-10, 0, AMOUNT, AMOUNT + 10, i128::MAX] {
        let mut s = Setup::new();
        s.fee = fee;
        s.approve(1230, EXPIRY + 100);
        s.authorize();
        assert_eq!(
            s.submit(),
            Err(Error::from_contract_error(
                BridgeError::InvalidMaxFee as u32
            )),
            "fee {fee}"
        );
        s.assert_funds(BALANCE, 1230);
    }
}

#[test]
fn smallest_and_largest_representable_fees_are_forwarded_exactly() {
    for (amount, fee) in [(AMOUNT, 10), (20, 10), (FEE_CAP + 10, FEE_CAP)] {
        let mut s = Setup::new();
        s.amount = amount;
        s.fee = fee;
        let expected = s.authorize();
        assert_eq!(s.submit(), Ok(()));
        assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
        s.assert_funds(BALANCE - amount, 0);
    }
}

#[test]
fn changing_the_max_fee_after_authorization_fails() {
    let mut s = Setup::new();
    s.authorize();
    s.fee += 10;
    assert!(s.submit().is_err());
    s.assert_funds(BALANCE, 0);
}

#[test]
fn missing_configuration_fails_before_approval() {
    let s = Setup::new();
    s.env.as_contract(&s.bridge.address, || {
        s.env
            .storage()
            .instance()
            .remove(&StablBridgeKeys::StablBridgeData);
    });
    s.authorize();
    assert_eq!(
        s.submit(),
        Err(Error::from_contract_error(
            BridgeError::ContractConfigInvalid as u32
        ))
    );
    s.assert_funds(BALANCE, 0);
}

#[test]
fn unrepresentable_seventh_decimal_is_rejected_before_approval() {
    for remainder in 1..=9 {
        for (amount, fee, error) in [
            (AMOUNT + remainder, FEE, BridgeError::InvalidAmount),
            (AMOUNT, FEE + remainder, BridgeError::InvalidMaxFee),
        ] {
            let mut s = Setup::new();
            s.amount = amount;
            s.fee = fee;
            s.authorize();
            assert_eq!(
                s.submit(),
                Err(Error::from_contract_error(error as u32)),
                "amount {amount}, fee {fee}"
            );
            s.assert_funds(BALANCE, 0);
        }
    }
}

#[test]
fn approval_window_includes_the_current_ledger_and_the_hundredth_ledger() {
    for expiry in [LEDGER, LEDGER + 100] {
        let mut s = Setup::new();
        s.expiry = expiry;
        let expected = s.authorize();
        assert_eq!(s.submit(), Ok(()));
        assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
        s.assert_funds(BALANCE - AMOUNT, 0);
    }
}

#[test]
fn out_of_range_expiry_preserves_the_existing_allowance() {
    for expiry in [LEDGER - 1, LEDGER + 101, u32::MAX] {
        let mut s = Setup::new();
        s.expiry = expiry;
        s.approve(1230, LEDGER + 200);
        s.authorize();
        assert_eq!(
            s.submit(),
            Err(Error::from_contract_error(
                BridgeError::InvalidExpiry as u32
            ))
        );
        s.assert_funds(BALANCE, 1230);
    }
}

#[test]
fn signed_approval_stays_valid_across_the_next_ledger_before_expiry() {
    let s = Setup::new();
    let expected = s.authorize();
    s.env.ledger().set_sequence_number(LEDGER + 1);
    assert_eq!(s.submit(), Ok(()));
    assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
    s.assert_funds(BALANCE - AMOUNT, 0);
}

#[test]
fn a_valid_signature_cannot_extend_an_expired_approval() {
    let s = Setup::new();
    s.authorize();
    s.env.ledger().set_sequence_number(EXPIRY + 1);
    assert_eq!(
        s.submit(),
        Err(Error::from_contract_error(
            BridgeError::InvalidExpiry as u32
        ))
    );
    s.assert_funds(BALANCE, 0);
}

fn assert_rejected(s: &Setup, error: BridgeError) {
    s.approve(1230, EXPIRY + 100);
    s.authorize();
    assert_eq!(s.submit(), Err(Error::from_contract_error(error as u32)));
    s.assert_funds(BALANCE, 1230);
}

#[test]
fn max_fee_may_reach_the_cap_but_not_exceed_it() {
    for (domain, cap) in [(6, FEE_CAP), (5, FEE_CAP), (0, ETH_FEE_CAP)] {
        let mut s = Setup::new();
        s.domain = domain;
        s.amount = BALANCE;
        s.fee = cap;
        let expected = s.authorize();
        assert_eq!(s.submit(), Ok(()), "domain {domain}");
        assert_eq!(s.env.auths(), std::vec![(s.caller.clone(), expected)]);
        s.assert_funds(0, 0);

        let mut s = Setup::new();
        s.domain = domain;
        s.amount = BALANCE;
        s.fee = cap + 10;
        assert_rejected(&s, BridgeError::InvalidMaxFee);
    }
}

#[test]
fn every_allowed_domain_is_accepted() {
    for domain in [0, 3, 5, 6, 7, 10, 26] {
        let mut s = Setup::new();
        s.domain = domain;
        s.authorize();
        assert_eq!(s.submit(), Ok(()), "domain {domain}");
    }
}

#[test]
fn a_domain_outside_the_allowlist_is_rejected_before_approval() {
    for domain in [1, 2, 4, 8, 9, 25, 27, u32::MAX] {
        let mut s = Setup::new();
        s.domain = domain;
        assert_rejected(&s, BridgeError::InvalidDomain);
    }
}

#[test]
fn an_evm_recipient_must_be_left_padded_with_twelve_zero_bytes() {
    // A 20-byte address written at the front of the word, a full 32-byte key,
    // and a single stray byte in the padding.
    let mut left_aligned = [0u8; 32];
    left_aligned[..20].fill(0x42);
    let mut stray = [0x42; 32];
    stray[..12].fill(0);
    stray[11] = 1;
    for recipient in [left_aligned, [0xa5; 32], stray] {
        let mut s = Setup::new();
        s.recipient = BytesN::from_array(&s.env, &recipient);
        assert_rejected(&s, BridgeError::InvalidRecipient);
    }
}

#[test]
fn a_zero_recipient_is_rejected_on_every_domain() {
    for domain in [5, 6] {
        let mut s = Setup::new();
        s.domain = domain;
        s.recipient = BytesN::from_array(&s.env, &[0; 32]);
        assert_rejected(&s, BridgeError::InvalidRecipient);
    }
}
