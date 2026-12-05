"""#2542: 6to4 (2002::/16) and local-use NAT64 (64:ff9b:1::/48) carry an IPv4 address, so they are refused."""
from __future__ import annotations

import pytest

from agent import embedding as emb


@pytest.mark.parametrize("address", ["2002:808:808::1", "2002::1", "2002:c0a8:101::1", "64:ff9b:1::808:808", "64:ff9b:1::1"])
def test_an_ipv6_form_that_carries_an_ipv4_address_is_not_a_local_address(address):
    assert emb.non_local_reason(address) == "a reserved address"
    r = emb.check_embedding_address(f"http://[{address}]:8080/v1")
    assert not r.ok and not r.transient and "a reserved address" in r.reason


@pytest.mark.parametrize("address", ["::1", "fd00::5", "::ffff:10.0.0.1"])
def test_the_local_ipv6_forms_still_pass(address):
    assert emb.non_local_reason(address) is None
