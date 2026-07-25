Status: BLOCKED

`docker build --no-cache --progress=plain -t canonical-fixture:latest .` could not be captured.

The Docker daemon itself was reachable (`docker info` / `docker ps` both exited 0), but every
attempt to pull the `python:3.12-slim` base image failed with a transient registry/CDN error
from `production.cloudfront.docker.com`:

```
failed to copy: httpReadSeeker: failed open: failed to do request: Get "https://production.cloudfront.docker.com/registry-v2/...": EOF
```

A different layer's blob failed to copy on each attempt (build attempt failed on the manifest
metadata layer; first `docker pull` retry failed on a different blob; second `docker pull` retry
failed on yet another blob), which points to a network-layer flake rather than a Dockerfile
problem. Three attempts were made (1 build + 2 pulls), exceeding the task's 2-honest-attempt
cutoff, so this fixture is marked BLOCKED rather than retried indefinitely.

The Dockerfile used (4 RUN layers: apt install, pip install core deps, pip install more deps,
write+list app files) is preserved below for re-capture once network access to Docker Hub's
CDN is stable:

```
FROM python:3.12-slim

RUN echo "layer 1: apt update" \
    && apt-get update \
    && apt-get install -y --no-install-recommends curl \
    && rm -rf /var/lib/apt/lists/*

RUN echo "layer 2: pip install core deps" \
    && pip install --no-cache-dir requests flask

RUN echo "layer 3: pip install more deps" \
    && pip install --no-cache-dir numpy pandas

RUN echo "layer 4: write app files and list them" \
    && mkdir -p /app \
    && for i in $(seq 1 20); do echo "print('module $i loaded')" > /app/mod_$i.py; done \
    && ls -la /app \
    && python3 -c "print('build sanity check ok')"

WORKDIR /app
CMD ["python3", "-c", "print('canonical docker fixture image')"]
```

Re-capture: `docker build --no-cache --progress=plain -t canonical-fixture:latest . > raw.stdout.txt 2> raw.stderr.txt; echo $? > exit-code.txt` from this directory (Dockerfile lives here).
