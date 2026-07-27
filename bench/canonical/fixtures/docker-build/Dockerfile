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
