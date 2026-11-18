"""The preflight expected-key list names exactly the keys compose.yaml passes to web (noevia#3101).

deploy/preflight/web-env-keys.txt is what up.sh checks the running web container against. noevia-core's
server suite compares it with compose.yaml too, but against a pinned noevia commit, so a key added here
without the list only fails there later. Same reading as core's tests/server/compose-env-keys.cjs: the
names under `environment:` of the `web:` service, by text. Only key names are read; no .env value is ever
read.
"""
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
PREFLIGHT_KEYS = ROOT / 'deploy/preflight/web-env-keys.txt'


def compose_env_keys(text, service):
    """Env-var names declared under `environment:` for `service` in compose text, or None."""
    lines = text.split('\n')
    try:
        start = lines.index(f'  {service}:')
    except ValueError:
        return None
    in_env = False
    keys = []
    for line in lines[start + 1:]:
        if re.match(r'^ {2}\S', line):
            break
        if re.match(r'^ {4}environment:\s*$', line):
            in_env = True
            continue
        if in_env and re.match(r'^ {4}\S', line):
            in_env = False
            continue
        if not in_env:
            continue
        match = re.match(r'^ {6}([A-Za-z_][A-Za-z0-9_]*):', line)
        if match:
            keys.append(match.group(1))
    return keys


def shipped_keys():
    return [line.strip() for line in PREFLIGHT_KEYS.read_text().split('\n') if line.strip()]


class PreflightWebEnvKeysTest(unittest.TestCase):
    def test_the_list_matches_compose_yaml_web(self):
        canonical = compose_env_keys((ROOT / 'compose.yaml').read_text(), 'web')
        self.assertTrue(canonical, 'compose.yaml has no web environment')
        self.assertEqual(shipped_keys(), sorted(canonical),
                         'deploy/preflight/web-env-keys.txt is stale relative to compose.yaml')

    def test_a_key_missing_from_the_list_is_caught(self):
        compose = '\n'.join([
            'services:', '  web:', '    image: x', '    environment:',
            '      KEPT: ${KEPT:-}', '      ADDED: ${ADDED:-}', '    ports: []', '  diary:',
            '    environment:', '      OTHER: x', ''])
        self.assertEqual(compose_env_keys(compose, 'web'), ['KEPT', 'ADDED'])
        self.assertNotEqual(['KEPT'], sorted(compose_env_keys(compose, 'web')))
        self.assertIsNone(compose_env_keys(compose, 'absent'))


if __name__ == '__main__':
    unittest.main()
