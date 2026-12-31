# Website

The page at <https://wsterm-ubzewn.amplify.app>, hosted on AWS Amplify Gen 3 in the `WSTERM` account.

- `public/`: the page. Plain HTML with no build and no dependencies, uploaded as it is. Its theme colors are copied from `src/themes.rs`.
- `infra/`: Terraform for the Amplify app and its IAM roles
- `deploy.sh`: uploads `public/`

The account and the `workloads-wsterm` CLI profile come from [aws-root-account-config](https://github.com/EgumaYuto/aws-root-account-config).

## Deploy

Nothing deploys on push. You need AWS CLI 2.43 or later.

```sh
aws sso login --profile workloads-wsterm
website/deploy.sh --env preview   # to check it first
website/deploy.sh                 # production
```

Always use the script. If the app does not exist, `aws amplifygen3 deploy` on its own creates one whose roles have `PowerUserAccess`.

## Infrastructure

```sh
cd website/infra
account=$(aws sts get-caller-identity --profile workloads-wsterm --query Account --output text)
terraform init -backend-config="bucket=wsterm-tfstate-$account"
terraform plan
terraform apply
```

The state is in the S3 bucket `wsterm-tfstate-<account ID>`, which was created by hand with versioning on and public access blocked.

To take the site down, run `terraform destroy`. The bucket and the CloudWatch log groups under `/aws/amplifygen3/wsterm` stay until you delete them.
