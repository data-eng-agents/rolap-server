ARG BASE_IMAGE=docker.devneeds.ir/library/python:3.12-slim
FROM ${BASE_IMAGE}

ARG DUCKDB_VERSION=2.0.0

RUN apt-get update && apt-get install -y --no-install-recommends \
        curl ca-certificates unzip && \
    rm -rf /var/lib/apt/lists/*

# Install DuckDB 2.x CLI alongside the Python package so both scripted runs
# (`python /scripts/02_simulate.py`) and interactive SQL (`duckdb -no-agent`) work.
RUN curl -fsSL "https://install.duckdb.org/v${DUCKDB_VERSION}/duckdb-cli-linux-amd64.tar.gz" \
        -o /tmp/duckdb.tar.gz && \
    tar -xzf /tmp/duckdb.tar.gz -C /usr/local/bin/ && \
    chmod +x /usr/local/bin/duckdb && \
    rm -f /tmp/duckdb.tar.gz

RUN pip install --no-cache-dir \
        "duckdb>=${DUCKDB_VERSION},<3.0.0" \
        "boto3>=1.35.0" \
        "requests>=2.32.0" \
        "pymysql>=1.1.1"

# Pre-cache DuckDB httpfs + iceberg extensions at build time (mirrors runtime default home)
RUN duckdb -c "INSTALL httpfs; LOAD httpfs; INSTALL iceberg; LOAD iceberg;" && \
    python -c "import duckdb; con = duckdb.connect(':memory:'); con.execute('INSTALL httpfs; INSTALL iceberg;')"

WORKDIR /scripts
