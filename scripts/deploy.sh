#!/usr/bin/env bash
# Build all contracts and deploy them to a Stellar network, recording the
# resulting contract IDs in deployments/<network>.json: the manifest that
# off-chain clients read to find the current contract addresses.
#
# Usage: scripts/deploy.sh <network> [identity] [name...]
#   network   testnet | mainnet
#   identity  Stellar CLI key alias to deploy from
#             (default: deployer on testnet, deployer-mainnet on mainnet)
#   name...   optional subset of contracts to (re)deploy; default is all.
#             Existing manifest entries for other contracts are left alone.
#
# Mainnet asks for confirmation unless CONFIRM=1 is set. There is no friendbot:
# the identity must already exist and hold enough XLM for the uploads.
#
# Mainnet never deploys a local build. It takes RELEASE_TAG=<contract>-v<version>
# and exactly one contract name, downloads that release's wasm (built and
# attested by .github/workflows/release.yml) and deploys it by hash.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

NETWORK="${1:?usage: scripts/deploy.sh <testnet|mainnet> [identity] [name...]}"
shift
case "$NETWORK" in
  testnet)
    PASSPHRASE="Test SDF Network ; September 2015"
    RPC_URL="https://soroban-testnet.stellar.org"
    HORIZON_URL="https://horizon-testnet.stellar.org"
    DEFAULT_IDENTITY=deployer
    ;;
  mainnet)
    PASSPHRASE="Public Global Stellar Network ; September 2015"
    RPC_URL="https://mainnet.sorobanrpc.com"
    HORIZON_URL="https://horizon.stellar.org"
    DEFAULT_IDENTITY=deployer-mainnet
    ;;
  *)
    echo "unknown network '$NETWORK' (expected testnet or mainnet)" >&2
    exit 1
    ;;
esac

IDENTITY="${1:-$DEFAULT_IDENTITY}"
shift $(( $# > 0 ? 1 : 0 ))
ONLY=("$@")
DEPLOYMENTS="deployments/${NETWORK}.json"
# Every CLI call carries the network explicitly so the script does not depend
# on a `stellar network add` having been run (the built-in mainnet entry has
# no RPC URL).
NET_ARGS=(--rpc-url "$RPC_URL" --network-passphrase "$PASSPHRASE")

if ! stellar keys public-key "$IDENTITY" >/dev/null 2>&1; then
  if [ "$NETWORK" = testnet ]; then
    echo "Identity '$IDENTITY' not found — generating and funding via friendbot"
    stellar keys generate "$IDENTITY" --network testnet --fund
  else
    echo "Identity '$IDENTITY' not found. Create it first, e.g." >&2
    echo "  stellar keys generate $IDENTITY   (then fund the printed G address)" >&2
    exit 1
  fi
fi
DEPLOYER_G=$(stellar keys public-key "$IDENTITY")
DEPLOYER_HEX=$(python3 -c "import base64,sys; print(base64.b32decode(sys.argv[1])[1:33].hex())" "$DEPLOYER_G")

if [ "$NETWORK" = mainnet ] && [ "${CONFIRM:-0}" != 1 ]; then
  echo "About to deploy to MAINNET from $IDENTITY ($DEPLOYER_G)."
  echo "Contracts: ${ONLY[*]:-all}. This spends real XLM and cannot be undone."
  read -r -p "Type 'mainnet' to continue: " answer
  [ "$answer" = mainnet ] || { echo "aborted"; exit 1; }
fi

REPO="STABL-Africa/stabl_contracts"
RELEASE_TAG="${RELEASE_TAG:-}"
WASM_DIR="target/wasm32v1-none/release"

if [ -n "$RELEASE_TAG" ]; then
  RELEASE_NAME="${RELEASE_TAG%-v*}"
  if [ ${#ONLY[@]} -ne 1 ] || [ "${ONLY[0]}" != "$RELEASE_NAME" ]; then
    echo "RELEASE_TAG=$RELEASE_TAG deploys exactly one contract: pass '$RELEASE_NAME' as the only name" >&2
    exit 1
  fi
  WASM_DIR=$(mktemp -d)
  echo "==> Downloading $RELEASE_NAME.wasm from release $RELEASE_TAG"
  curl -fsSL -o "$WASM_DIR/$RELEASE_NAME.wasm" \
    "https://github.com/$REPO/releases/download/$RELEASE_TAG/$RELEASE_NAME.wasm"
  RELEASE_SHA=$(shasum -a 256 "$WASM_DIR/$RELEASE_NAME.wasm" | cut -d' ' -f1)
  echo "    sha256 $RELEASE_SHA"
  # Presence check only: confirms GitHub holds a build attestation for this
  # exact wasm. It does not verify the attestation's signature.
  if ! curl -fsSL "https://api.github.com/repos/$REPO/attestations/sha256:$RELEASE_SHA" \
      | python3 -c "import json,sys; sys.exit(0 if json.load(sys.stdin).get('attestations') else 1)"; then
    echo "no build attestation found for sha256:$RELEASE_SHA in $REPO" >&2
    exit 1
  fi
  echo "    build attestation found"
elif [ "$NETWORK" = mainnet ]; then
  echo "mainnet deploys need RELEASE_TAG=<contract>-v<version> and that one contract name" >&2
  exit 1
else
  echo "==> Building contracts"
  stellar contract build
fi

# Merge one entry into the manifest, creating the file on first use.
record() {
  python3 - "$DEPLOYMENTS" "$NETWORK" "$PASSPHRASE" "$RPC_URL" "$HORIZON_URL" "$@" <<'PY'
import json, os, sys, datetime
path, network, passphrase, rpc, horizon, name, field, value = sys.argv[1:9]
wasm_hash, release = (sys.argv[9:11] + ["", ""])[:2]
data = {}
if os.path.exists(path):
    with open(path) as f:
        data = json.load(f)
data.setdefault("network", network)
data.setdefault("network_passphrase", passphrase)
data.setdefault("rpc_url", rpc)
data.setdefault("horizon_url", horizon)
entry = data.setdefault("contracts", {}).setdefault(name, {})
stamp = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
if field == "id":
    # A fresh instance replaces any previous entry wholesale.
    entry = data["contracts"][name] = {"id": value, "deployed_at": stamp}
    if wasm_hash:
        entry["wasm_hash"] = wasm_hash
else:
    entry["wasm_hash"] = value
    entry["uploaded_at"] = stamp
if release:
    entry["release"] = release
else:
    entry.pop("release", None)
os.makedirs(os.path.dirname(path), exist_ok=True)
with open(path, "w") as f:
    json.dump(data, f, indent=2)
    f.write("\n")
PY
}

# Upload a contract's wasm and print its on-chain hash. The hash the network
# reports must equal the sha256 of the file we meant to upload.
upload_wasm() {
  local name=$1 wasm="$WASM_DIR/$1.wasm"
  local expected hash
  expected=$(shasum -a 256 "$wasm" | cut -d' ' -f1)
  hash=$(stellar contract upload \
    --wasm "$wasm" \
    --source "$IDENTITY" \
    "${NET_ARGS[@]}" | tail -1)
  if [ "$hash" != "$expected" ]; then
    echo "$name: uploaded wasm hash $hash does not match local file $expected" >&2
    exit 1
  fi
  echo "$hash"
}

# Upload, then instantiate from the uploaded hash rather than from the file,
# so the instance provably runs the wasm that was checked.
deploy() {
  local name=$1
  shift
  echo "==> Deploying $name"
  local hash id
  hash=$(upload_wasm "$name")
  echo "    $name wasm_hash -> $hash"
  id=$(stellar contract deploy \
    --wasm-hash "$hash" \
    --source "$IDENTITY" \
    "${NET_ARGS[@]}" \
    --alias "${name}" \
    "$@" | tail -1)
  echo "    $name -> $id"
  record "$name" id "$id" "$hash" "$RELEASE_TAG"
}

# Upload a contract's wasm without instantiating it, recording the wasm hash.
# For contracts that are deployed per user (one instance per smart account),
# the hash is what the server needs, not an instance ID.
upload() {
  local name=$1
  echo "==> Uploading $name wasm"
  local hash
  hash=$(upload_wasm "$name")
  echo "    $name wasm_hash -> $hash"
  record "$name" wasm_hash "$hash" "" "$RELEASE_TAG"
}

# True when no subset was given, or when $1 is in the subset.
wanted() {
  [ ${#ONLY[@]} -eq 0 ] && return 0
  local n
  for n in "${ONLY[@]}"; do [ "$n" = "$1" ] && return 0; done
  return 1
}

# smart_account: minimal reference contract, testnet only. Constructor takes
# the initial ed25519 signer set; start with the deployer key so the account
# is immediately usable for flow testing.
if [ "$NETWORK" = testnet ]; then
  wanted smart_account && deploy smart_account -- --signers "[\"$DEPLOYER_HEX\"]"
fi

# stabl_passkey_verifier: stateless WebAuthn verifier, no constructor, no
# admin. One instance per network, shared by every passkey smart account.
wanted stabl_passkey_verifier && deploy stabl_passkey_verifier

# stabl_p256_verifier: stateless raw secp256r1 verifier for device-bound keys
# (Secure Enclave / StrongBox). No constructor, no admin, one per network.
wanted stabl_p256_verifier && deploy stabl_p256_verifier

# stabl_threshold_policy: M-of-N threshold policy, stateful but keyed per
# (account, rule). No constructor, no admin, one per network.
wanted stabl_threshold_policy && deploy stabl_threshold_policy

# stabl_spending_limit_policy: rolling-window cap per (account, rule), only on
# CallContract(token) rules. No constructor, no admin, one per network.
wanted stabl_spending_limit_policy && deploy stabl_spending_limit_policy

# stabl_multi_signer: instantiated per user by the server with that
# user's signers, so only the wasm is uploaded here.
wanted stabl_multi_signer && upload stabl_multi_signer

# stabl_account_factory: pins the multi signer wasm hash from the manifest and
# deploys per-user accounts on request. Redeploy it whenever the multi signer
# wasm changes.
if wanted stabl_account_factory; then
  ACCOUNT_WASM_HASH=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['contracts']['stabl_multi_signer']['wasm_hash'])" "$DEPLOYMENTS")
  deploy stabl_account_factory -- --wasm_hash "$ACCOUNT_WASM_HASH"
fi

# stabl_escrow: shared escrow keyed per (sender, transaction_id). 
if [ "$NETWORK" = testnet ]; then
  wanted stabl_escrow && deploy stabl_escrow
fi

# stabl_bridge: wrapper over the CCTP TokenMessengerMinter. The constructor
# pins the messenger and the USDC asset contract; fee caps and destination
# domains are constants in the contract. No admin and no upgrade: changing any
# of these is a new deployment.
if wanted stabl_bridge; then
  case "$NETWORK" in
    testnet)
      BRIDGE_TMM=CDNG7HXAPBWICI2E3AUBP3YZWZELJLYSB6F5CC7WLDTLTHVM74SLRTHP
      BRIDGE_TOKEN=CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA
      ;;
    mainnet)
      BRIDGE_TMM=CAE2G5Z77UP7GYPYGFOWFGW7C7J6I4YP2AFGSADRKQY62SYUFLPNFTXL
      BRIDGE_TOKEN=CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75
      ;;
  esac
  deploy stabl_bridge -- --tmm "$BRIDGE_TMM" --token "$BRIDGE_TOKEN"
fi

echo
echo "Deployments written to $DEPLOYMENTS"
cat "$DEPLOYMENTS"
