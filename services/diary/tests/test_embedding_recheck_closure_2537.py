"""#2537: a held-back address that is still unresolvable is rechecked as itself, not as the other held-back address."""
from __future__ import annotations

from agent import embedding as emb

from tests.test_embedding_migration_1636 import _env_config, _Net


def test_each_held_back_address_reschedules_its_own_recheck(tmp_path):
    config = _env_config(tmp_path, embed_base_url="http://embed:8080/v1", embed_next_model="gemma-test",
                         embed_next_profile="embeddinggemma-2", embed_next_base_url="http://embed-next:8080/v1")
    net = _Net(failing=10_000)
    net.guard(config)
    assert config.active().profile == "unavailable" and config.next() is None
    (active_again, _s1), (_next_again, _s2) = net.scheduled
    net.scheduled.clear()
    active_again()  # the network is still down: the active address must ask again about the ACTIVE address
    assert len(net.scheduled) == 1
    net.failing = 0  # now the network comes up, but only the active address resolves
    net.answers = {"embed": ["10.0.0.6"]}
    net.scheduled.pop(0)[0]()
    assert config.active().profile == "nomic-v1" and config.active().base_url == "http://embed:8080/v1"
    assert config.next() is None, "the next address is still held back and must not be released by the active recheck"
