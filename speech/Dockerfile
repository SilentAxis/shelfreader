FROM python:3.12-slim-bookworm
ARG DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends libsndfile1 espeak-ng ca-certificates tzdata && rm -rf /var/lib/apt/lists/*
WORKDIR /service
COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt
COPY service.py normalize.py benchmark.py ./
RUN mkdir -p /models && chmod 777 /models
ENV MODELS=/models PYTHONUNBUFFERED=1 HOME=/tmp
USER 1000:1000
EXPOSE 8001
HEALTHCHECK --interval=30s --timeout=5s --start-period=10m CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8001/health')"
CMD ["uvicorn", "service:app", "--host", "0.0.0.0", "--port", "8001", "--workers", "1"]
