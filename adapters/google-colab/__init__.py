"""Google Colab adapter package."""

from .colab_cli_adapter import (
    CliResult,
    CliRunner,
    ColabAdapterError,
    ColabJobResult,
    ColabRuntimeSpec,
    GoogleColabCliAdapter,
)

__all__ = [
    "CliResult",
    "CliRunner",
    "ColabAdapterError",
    "ColabJobResult",
    "ColabRuntimeSpec",
    "GoogleColabCliAdapter",
]
