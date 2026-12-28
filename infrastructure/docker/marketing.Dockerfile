FROM python:3.13-slim
COPY --from=ghcr.io/astral-sh/uv:0.11 /uv /usr/local/bin/uv
WORKDIR /app
ENV UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy PATH=/app/.venv/bin:$PATH
COPY backend/python-services/pyproject.toml backend/python-services/uv.lock ./
RUN uv sync --locked --no-dev --no-install-project
COPY backend/python-services/ ./
RUN uv sync --locked --no-dev && useradd --system --uid 10001 businessos
USER businessos
EXPOSE 8090
