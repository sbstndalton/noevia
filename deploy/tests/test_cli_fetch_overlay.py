"""compose.cli-fetch.yaml (the runner's updater, step 1): Security's condition is that the worker's confinement is real
from the first step. This reads the compose file as data: no homes, no keys, no runner socket, no account network,
unprivileged, a read-only system, and out to the makers' download hosts only, through its own egress proxy."""
import copy
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]


def scalar(v):
    if v.startswith('[') and v.endswith(']'):
        return [scalar(x.strip()) for x in v[1:-1].split(',')]
    if v[0] in '"\'' and v[-1] == v[0]:
        return v[1:-1]
    assert v[0] not in '&*!|>{%@`"\'[', f'not read here: {v}'
    return {'true': True, 'false': False}.get(v, v)


def read(text):
    """The plain part of YAML this one file uses (the tests here run without PyYAML). Anything else is an error."""
    lines = [(len(l) - len(l.lstrip()), l.strip()) for l in text.splitlines() if l.strip() and l.lstrip()[0] != '#']

    def block(at):
        out = None
        while lines and lines[0][0] == at:
            line = lines.pop(0)[1]
            assert ' #' not in line and '\t' not in line, line
            if line.startswith('- '):
                out = [] if out is None else out
                out.append(scalar(line[2:]))
                continue
            key, colon, value = line.partition(':')
            assert colon and re.fullmatch(r'[A-Za-z_][\w-]*', key) and value[:1] in ('', ' '), line
            out = {} if out is None else out
            assert key not in out, f'{key} twice'
            value = value.strip()
            if value:
                out[key] = {} if value == '{}' else scalar(value)
            else:
                out[key] = block(lines[0][0]) if lines and lines[0][0] > at else None
        assert not lines or lines[0][0] < at, lines[:1]
        return out
    return block(0)


def names(text, kind):
    """What a compose file declares under a top-level `kind:`."""
    part = re.search(rf'(?ms)^{kind}:\n(.*?)(?=^\S|\Z)', text)
    return set(re.findall(r'(?m)^  ([\w-]+):', part.group(1))) if part else set()


RUNNER = (ROOT / 'compose.cli-runner.yaml').read_text()
BASE = (ROOT / 'compose.yaml').read_text()
OVERLAY = read((ROOT / 'compose.cli-fetch.yaml').read_text())

HOSTS = {'downloads.claude.ai', 'github.com', 'release-assets.githubusercontent.com',
         'antigravity-cli-auto-updater-974169037036.us-central1.run.app'}
# Everything the two containers may say. A key that is not here (privileged, cap_add, ports, devices, env_file,
# secrets, network_mode, extra_hosts, pid, volumes_from …) is a finding until somebody has thought about it.
KEYS = {'profiles', 'build', 'image', 'init', 'restart', 'read_only', 'user', 'cap_drop', 'security_opt', 'mem_limit',
        'pids_limit', 'cpus', 'depends_on', 'environment', 'volumes', 'networks'}


def findings(c):
    """Why this overlay does not confine the worker; empty when it does."""
    out = []

    def want(ok, what):
        if not ok:
            out.append(what)

    s, nets = c['services'], c['networks']
    want(set(s) == {'cli-fetch', 'cli-fetch-egress', 'web'}, 'services')
    worker, proxy, web = s['cli-fetch'], s['cli-fetch-egress'], s['web']
    for name, v in (('worker', worker), ('proxy', proxy)):
        want(set(v) <= KEYS, f'{name}: unknown setting')
        want(v.get('profiles') == ['cli-fetch'], f'{name}: profile')
        want(v.get('read_only') is True, f'{name}: read-only system')
        want(v.get('cap_drop') == ['ALL'], f'{name}: capabilities')
        want(v.get('security_opt') == ['no-new-privileges:true'], f'{name}: new privileges')
        want(re.fullmatch(r'[1-9]\d{3,}:[1-9]\d{3,}', str(v.get('user'))), f'{name}: unprivileged user')
        want('mem_limit' in v and 'pids_limit' in v, f'{name}: limits')
    want(worker.get('user') != proxy.get('user'), 'worker and proxy share a user')
    # Folders: the worker its own, the proxy none, web that one read-only.
    want(worker.get('volumes') == ['cli-look:/state'], 'worker: folders')
    want('volumes' not in proxy, 'proxy: folders')
    want(web.get('volumes') == ['cli-look:/run/noevia-cli-look:ro'], 'web: folders')
    want(c['volumes'] == {'cli-look': None}, 'volumes')
    # Networks: the worker sits alone with its proxy, without a route; only the proxy has a way out.
    want(worker.get('networks') == ['cli-look'], 'worker: networks')
    want(proxy.get('networks') == ['cli-look', 'cli-look-out'], 'proxy: networks')
    want('networks' not in web, 'web: networks')
    want(nets == {'cli-look': {'internal': True}, 'cli-look-out': {}}, 'networks')
    # What they are told: the worker its proxy and folder, the proxy one fixed grant for exactly these hosts.
    env = worker.get('environment', {})
    want(set(env) == {'CLI_FETCH_PROXY', 'CLI_FETCH_STATE'}, 'worker: environment')
    want(re.fullmatch(r'http://look:\$\{CLI_FETCH_EGRESS_TOKEN:\?[^}]*\}@cli-fetch-egress:8042',
                      env.get('CLI_FETCH_PROXY', '')), 'worker: proxy')
    env = proxy.get('environment', {})
    want(set(env) == {'CODE_EGRESS_STATIC_TASK', 'CODE_EGRESS_STATIC_TOKEN', 'CODE_EGRESS_STATIC_DOMAINS',
                      'CODE_EGRESS_BIND', 'CODE_EGRESS_PORT', 'CODE_EGRESS_MAX_CONNECTIONS'}, 'proxy: environment')
    want(str(env.get('CODE_EGRESS_STATIC_TOKEN', '')).startswith('${CLI_FETCH_EGRESS_TOKEN:?'), 'proxy: token')
    want(set(env.get('CODE_EGRESS_STATIC_DOMAINS', '').split(',')) == {'=' + h for h in HOSTS}, 'proxy: hosts')
    return out


class CliFetchOverlay(unittest.TestCase):
    def test_the_worker_is_confined(self):
        self.assertEqual(findings(OVERLAY), [])

    def test_the_check_sees_every_way_out(self):
        """Each condition broken once: the check above must notice."""
        def broken(change):
            c = copy.deepcopy(OVERLAY)
            change(c, c['services']['cli-fetch'], c['services']['cli-fetch-egress'])
            return findings(c)
        for why, change in {
            'worker: folders': lambda c, w, p: w['volumes'].append('/homes:/homes'),
            'proxy: folders': lambda c, w, p: p.update(volumes=['cli-run:/run/noevia-cli']),
            'worker: networks': lambda c, w, p: w['networks'].append('cli'),
            'proxy: networks': lambda c, w, p: p['networks'].append('default'),
            'networks': lambda c, w, p: c['networks'].update({'cli-look': {}}),
            'worker: capabilities': lambda c, w, p: w.pop('cap_drop'),
            'worker: unknown setting': lambda c, w, p: w.update(privileged=True),
            'worker: new privileges': lambda c, w, p: w.pop('security_opt'),
            'worker: read-only system': lambda c, w, p: w.update(read_only=False),
            'worker: unprivileged user': lambda c, w, p: w.update(user='0:0'),
            'worker: environment': lambda c, w, p: w['environment'].update(SECRETS_KEY='x'),
            'worker: proxy': lambda c, w, p: w['environment'].update(CLI_FETCH_PROXY='http://cli-egress:8041'),
            'proxy: hosts': lambda c, w, p: p['environment'].update(
                CODE_EGRESS_STATIC_DOMAINS=p['environment']['CODE_EGRESS_STATIC_DOMAINS'] + ',=api.anthropic.com'),
            'proxy: environment': lambda c, w, p: p['environment'].update(CODE_EGRESS_STATIC_PUBLIC_ANY='1'),
            'web: folders': lambda c, w, p: c['services']['web'].update(volumes=['cli-look:/run/noevia-cli-look']),
        }.items():
            with self.subTest(why):
                self.assertIn(why, broken(change))
        # A host as a suffix rule would let every page below it through.
        self.assertIn('proxy: hosts', broken(lambda c, w, p: p['environment'].update(
            CODE_EGRESS_STATIC_DOMAINS=p['environment']['CODE_EGRESS_STATIC_DOMAINS'].replace('=github.com', 'github.com'))))

    def test_nothing_is_shared_with_the_runner_or_the_app(self):
        self.assertEqual(names(RUNNER, 'networks'), {'cli', 'cli-out'})
        self.assertEqual(names(RUNNER, 'volumes'), {'cli-run', 'cli-egress-grants'})
        for other in (RUNNER, BASE):
            for kind in ('networks', 'volumes'):
                self.assertEqual(set(OVERLAY[kind]) & names(other, kind), set(), kind)
            self.assertNotIn('cli-look', other)
            self.assertNotIn('cli-fetch', other)

    def test_no_host_is_one_the_runner_signs_in_or_answers_through(self):
        rules = (ROOT / 'rs/bins/cli-runner/src/egress.rs').read_text()
        runner = set(re.findall(r'"=([a-z0-9.-]+)"', rules))
        self.assertIn('api.anthropic.com', runner)
        self.assertEqual(HOSTS & runner, set())

    def test_the_program_has_the_same_hosts(self):
        net = (ROOT / 'rs/bins/cli-fetch/src/net.rs').read_text()
        listed = re.search(r'pub const HOSTS: \[&str; \d+\] = \[(.*?)\];', net, re.S).group(1)
        self.assertEqual(set(re.findall(r'"([^"]+)"', listed)), HOSTS)

    def test_the_switch_defaults_off(self):
        self.assertEqual(OVERLAY['services']['web']['environment']['NOEVIA_FEATURE_CLI_UPDATE_LOOK'],
                         '${NOEVIA_FEATURE_CLI_UPDATE_LOOK:-}')

    def test_the_program_can_start_nothing(self):
        """It holds no code that runs or unpacks anything, and the image has only this one program added."""
        for f in (ROOT / 'rs/bins/cli-fetch/src').glob('*.rs'):
            self.assertNotRegex(f.read_text(), r'process::Command|std::os::unix::process|libloading|flate2|\btar::|zip::', f.name)
        docker = (ROOT / 'deploy/cli-fetch/Dockerfile').read_text()
        runtime = docker[docker.index('AS runtime'):]
        self.assertEqual(re.findall(r'(?m)^COPY .*', runtime),
                         ['COPY --from=build /src/target/release/cli-fetch /usr/local/bin/cli-fetch'])
        self.assertRegex(runtime, r'\nUSER 65533:65533\n')


if __name__ == '__main__':
    unittest.main()
