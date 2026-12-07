"""The installed distribution is ``oxap-sdk`` and ships only ``oxap_sdk``."""

from __future__ import annotations

import importlib.metadata

import oxap_sdk


def test_distribution_is_oxap_sdk_at_the_package_version() -> None:
    assert importlib.metadata.version("oxap-sdk") == oxap_sdk.__version__ == "0.2.1"
