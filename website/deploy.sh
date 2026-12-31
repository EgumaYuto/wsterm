#!/usr/bin/env bash
# Uploads website/public to Amplify Gen 3. Deploys to production unless --env says otherwise.
# Usage: website/deploy.sh [options of `aws amplifygen3 deploy`, such as --env preview]
set -euo pipefail
cd "$(dirname "$0")"

unset AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY AWS_SESSION_TOKEN
export AWS_PROFILE=workloads-wsterm AWS_REGION=ap-northeast-1

# Without an app, `deploy` would create one with PowerUserAccess roles.
aws amplifygen3 app get --app wsterm >/dev/null || {
  echo "error: cannot find the app. Sign in with 'aws sso login --profile $AWS_PROFILE', or create it with Terraform (see website/README.md)" >&2
  exit 1
}

exec aws amplifygen3 deploy --app wsterm --prebuilt public --env production "$@"
