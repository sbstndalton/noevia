"""Source contract: the Code sandbox override hands the supervisor selector to the container."""
import pathlib
import unittest
from test_code_engine_relay_1853 import service_block, entries, sub_block

ROOT = pathlib.Path(__file__).resolve().parents[2]


class CodeSandboxSupervisorSelector(unittest.TestCase):
    def setUp(self):
        text = (ROOT / 'deploy/examples/code-sandbox.override.yml').read_text()
        self.env = entries(sub_block(service_block(text, 'code-sandbox'), 'environment'))

    def test_selector_defaults_to_node_and_treats_empty_as_node(self):
        # The image's entrypoint refuses an empty value, so the default must cover empty too (:-).
        self.assertIn('CODE_SANDBOX_SUPERVISOR_IMPL: ${CODE_SANDBOX_SUPERVISOR_IMPL:-node}', self.env)

    def test_bridge_selector_is_still_passed_beside_it(self):
        self.assertIn('SANDBOX_BRIDGE_IMPL: ${SANDBOX_BRIDGE_IMPL:-js}', self.env)


if __name__ == '__main__':
    unittest.main()
