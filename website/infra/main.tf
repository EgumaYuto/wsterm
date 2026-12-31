data "aws_caller_identity" "current" {}

locals {
  account_id = data.aws_caller_identity.current.account_id
  profile    = "workloads-wsterm"
  region     = "ap-northeast-1"
  app_name   = "wsterm"

  environments = toset(["preview", "production"])

  app_arn        = "arn:aws:amplifygen3:${local.region}:${local.account_id}:app/${local.app_name}"
  log_arn_prefix = "arn:aws:logs:${local.region}:${local.account_id}:log-group:/aws/amplifygen3/${local.app_name}"

  tags = {
    Project   = local.app_name
    ManagedBy = "terraform"
  }
}

# The site is static, so it has no backend and no build. website/deploy.sh uploads the files.
resource "awscc_amplifygen3_app" "this" {
  app_name = local.app_name

  preview_environment = {
    environment_role_arn             = aws_iam_role.environment["preview"].arn
    environment_role_permission_mode = "SCOPED"
  }

  production_environment = {
    environment_role_arn             = aws_iam_role.environment["production"].arn
    environment_role_permission_mode = "SCOPED"
  }

  tags = [for k, v in local.tags : { key = k, value = v }]

  depends_on = [time_sleep.role_propagation]
}

# The roles that `aws amplifygen3 create` makes have PowerUserAccess. These can only write logs.
data "aws_iam_policy_document" "trust" {
  for_each = local.environments

  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["amplifygen3.amazonaws.com"]
    }

    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.account_id]
    }

    condition {
      test     = "StringEquals"
      variable = "aws:SourceArn"
      values   = ["${local.app_arn}/environment/${each.key}"]
    }
  }
}

data "aws_iam_policy_document" "logs" {
  for_each = local.environments

  statement {
    actions = ["logs:CreateLogGroup", "logs:CreateLogStream", "logs:PutLogEvents"]
    resources = [
      "${local.log_arn_prefix}/build:*",
      "${local.log_arn_prefix}/${each.key}/runtime-logs.local:*",
    ]
  }
}

resource "aws_iam_role" "environment" {
  for_each = local.environments

  name               = "${local.app_name}-${each.key}-amplify"
  description        = "Amplify Gen 3 environment role for ${local.app_name} (${each.key})"
  assume_role_policy = data.aws_iam_policy_document.trust[each.key].json
}

resource "aws_iam_role_policy" "logs" {
  for_each = local.environments

  name   = "logs"
  role   = aws_iam_role.environment[each.key].id
  policy = data.aws_iam_policy_document.logs[each.key].json
}

# Amplify checks the roles, which fails until new ones have propagated.
resource "time_sleep" "role_propagation" {
  create_duration = "15s"

  triggers = {
    roles    = join(",", [for r in aws_iam_role.environment : r.arn])
    policies = join(",", [for p in aws_iam_role_policy.logs : p.policy])
  }
}
