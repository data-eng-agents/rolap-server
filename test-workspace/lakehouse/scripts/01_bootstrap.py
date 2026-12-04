"""Idempotent bootstrap: wait for services, create the bucket, create the Polaris catalog."""
import boto3
import requests
from botocore.config import Config
from botocore.exceptions import ClientError

import common as c


def ensure_bucket():
    s3 = boto3.client(
        "s3",
        endpoint_url=c.S3_ENDPOINT,
        region_name=c.S3_REGION,
        aws_access_key_id=c.S3_KEY,
        aws_secret_access_key=c.S3_SECRET,
        config=Config(
            s3={"addressing_style": "path"},
            request_checksum_calculation="when_required",
            response_checksum_validation="when_required",
        ),
    )
    try:
        s3.head_bucket(Bucket=c.BUCKET)
        c.log(f"bucket '{c.BUCKET}' already exists")
    except ClientError:
        s3.create_bucket(Bucket=c.BUCKET)
        c.log(f"bucket '{c.BUCKET}' created")


def ensure_catalog():
    token = c.polaris_token()
    hdr = {"Authorization": f"Bearer {token}", "Content-Type": "application/json"}
    api = f"{c.POLARIS_URL}/api/management/v1"

    if requests.get(f"{api}/catalogs/{c.CATALOG}", headers=hdr, timeout=10).status_code == 200:
        c.log(f"catalog '{c.CATALOG}' already exists")
        return

    storage = {
        "storageType": "S3",
        "allowedLocations": [f"s3://{c.BUCKET}"],
        "endpoint": c.S3_ENDPOINT,
        "endpointInternal": c.S3_ENDPOINT,
        "pathStyleAccess": True,
    }
    if not c.VENDED:
        storage["stsUnavailable"] = True

    body = {
        "catalog": {
            "name": c.CATALOG,
            "type": "INTERNAL",
            "readOnly": False,
            "properties": {"default-base-location": f"s3://{c.BUCKET}"},
            "storageConfigInfo": storage,
        }
    }
    r = requests.post(f"{api}/catalogs", headers=hdr, json=body, timeout=15)
    r.raise_for_status()

    r = requests.put(
        f"{api}/catalogs/{c.CATALOG}/catalog-roles/catalog_admin/grants",
        headers=hdr,
        timeout=10,
        json={"type": "catalog", "privilege": "CATALOG_MANAGE_CONTENT"},
    )
    r.raise_for_status()
    c.log(f"catalog '{c.CATALOG}' created (vended credentials: {c.VENDED})")


if __name__ == "__main__":
    c.wait_http(c.POLARIS_HEALTH, "Polaris")
    c.wait_http(c.S3_ENDPOINT, "RustFS")
    ensure_bucket()
    ensure_catalog()
