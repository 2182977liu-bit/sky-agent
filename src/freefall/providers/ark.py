"""Doubao via Volcano Ark Coding Plan: the user's Doubao subscription key.

The Coding Plan endpoint speaks OpenAI Chat Completions at
``https://ark.cn-beijing.volces.com/api/coding/v3`` (NOT /api/v3, which bills
separately). Vision models such as doubao-seed-2.1-pro can plan from the
screen; ``ark-code-latest`` is the plan's default coding model.

The Doubao *CLI* is deliberately not used here: its non-interactive mode only
takes text and runs its own tools, so it cannot receive screenshots and would
nest a second acting agent inside this one.
"""

from __future__ import annotations

import os
from typing import Sequence

from ..commands import model_space
from ._http import sse_json
from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec
from .openai_compatible import OpenAICompatibleProvider, build_payload

DEFAULT_BASE_URL = "https://ark.cn-beijing.volces.com/api/coding/v3"
KEY_ENV = "ARK_API_KEY"


class ArkProvider(OpenAICompatibleProvider):
    supports_images = True
    supports_audio_in = False
    vendor = "ark"

    def __init__(self, model: str, api_key: str | None, base_url: str):
        super().__init__(model, api_key, base_url, vendor="ark")
        self.coordinate_space = model_space(model)

    def payload(self, messages: list[Message], images: Sequence[Frame], max_tokens: int) -> dict:
        p = build_payload(self.model, messages, images, max_tokens)
        # Coding-plan quota is for coding/agent turns; keep thinking off so a
        # planner turn does not burn reasoning tokens it does not need.
        p["thinking"] = {"type": "disabled"}
        return p


def create(model: str, config) -> ArkProvider:
    key = config.api_key("ark") or os.environ.get(KEY_ENV)
    base = config.base_url("ark") or DEFAULT_BASE_URL
    return ArkProvider(model, key, base)
