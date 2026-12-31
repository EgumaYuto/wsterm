terraform {
  required_version = ">= 1.12"

  backend "s3" {
    bucket              = "wsterm-tfstate-463640638467"
    key                 = "website/terraform.tfstate"
    region              = "ap-northeast-1"
    profile             = "workloads-wsterm"
    allowed_account_ids = ["463640638467"]
    encrypt             = true
    use_lockfile        = true
  }

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.75"
    }
    # The aws provider has no Amplify Gen 3 resources yet (December 2026).
    awscc = {
      source  = "hashicorp/awscc"
      version = "~> 1.112"
    }
    time = {
      source  = "hashicorp/time"
      version = "~> 0.13"
    }
  }
}

provider "aws" {
  region              = local.region
  profile             = local.profile
  allowed_account_ids = [local.account_id]

  default_tags {
    tags = local.tags
  }
}

provider "awscc" {
  region  = local.region
  profile = local.profile
}
