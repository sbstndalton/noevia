"""Offline adversarial archive cases for the native verifier image source pin."""
import gzip
import hashlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import urllib.request

SPEC = importlib.util.spec_from_file_location('source', Path(__file__).parents[1] / 'verify-native-source.py')
source = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(source)


def archive(rows, stamp=1):
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode='w') as tar:
        for name, kind, payload, mode in rows:
            info = tarfile.TarInfo(name)
            info.mtime = stamp
            info.uid = stamp
            info.gid = stamp
            info.mode = mode
            if kind == 'directory':
                info.type = tarfile.DIRTYPE
            elif kind == 'symlink':
                info.type = tarfile.SYMTYPE
                info.linkname = payload
            elif kind == 'hardlink':
                info.type = tarfile.LNKTYPE
                info.linkname = payload
            else:
                info.size = len(payload)
            tar.addfile(info, io.BytesIO(payload) if kind == 'file' else None)
    return output.getvalue()


ROWS = [('root', 'directory', None, 0o755),
        ('root/src', 'directory', None, 0o755),
        ('root/src/main', 'file', b'reviewed source', 0o644),
        ('root/build', 'file', b'#!/bin/sh\n', 0o755)]


class ReviewedSource(unittest.TestCase):
    def test_compression_owner_timestamp_do_not_change_content_pin(self):
        first = archive(ROWS)
        digest, _ = source.inspect(first, 'root')
        second = gzip.compress(archive(list(reversed(ROWS)), stamp=900), mtime=99)
        self.assertEqual(source.inspect(second, 'root')[0], digest)
        with tempfile.TemporaryDirectory() as parent:
            dest = Path(parent) / 'verified'
            self.assertEqual(source.extract(second, 'root', digest, dest), digest)
            self.assertEqual((dest / 'src/main').read_bytes(), b'reviewed source')
            self.assertEqual((dest / 'build').stat().st_mode & 0o7777, 0o755)
            self.assertEqual((dest / 'src/main').stat().st_mode & 0o7777, 0o644)
            with self.assertRaises(FileExistsError):
                source.extract(first, 'root', digest, dest)

    def test_contents_path_set_and_exec_mode_are_bound_before_any_write(self):
        digest, _ = source.inspect(archive(ROWS), 'root')
        variants = [ROWS[:-1], ROWS + [('root/extra', 'file', b'x', 0o644)],
                    ROWS[:-1] + [('root/build', 'file', b'changed', 0o755)],
                    ROWS[:-1] + [('root/build', 'file', ROWS[-1][2], 0o644)]]
        for rows in variants:
            with self.subTest(rows=rows), tempfile.TemporaryDirectory() as parent:
                dest = Path(parent) / 'untouched'
                with self.assertRaises(ValueError):
                    source.extract(archive(rows), 'root', digest, dest)
                self.assertFalse(dest.exists())

    def test_relative_links_are_preserved_but_never_traversed(self):
        rows = ROWS + [('root/link', 'symlink', 'src/main', 0o777)]
        data = archive(rows)
        digest, _ = source.inspect(data, 'root')
        with tempfile.TemporaryDirectory() as parent:
            dest = Path(parent) / 'verified'
            source.extract(data, 'root', digest, dest)
            self.assertTrue((dest / 'link').is_symlink())
            self.assertEqual((dest / 'link').read_bytes(), b'reviewed source')
        bad = rows + [('root/link/child', 'file', b'outside', 0o644)]
        with self.assertRaises(ValueError):
            source.inspect(archive(bad), 'root')

    def test_refuses_ambiguous_escaping_duplicate_and_unsupported_entries(self):
        bad = [ROWS + [ROWS[-1]], ROWS + [ROWS[0]],
               ROWS + [('other/file', 'file', b'x', 0o644)],
               ROWS + [('root/../escape', 'file', b'x', 0o644)],
               ROWS + [('root/src//bad', 'file', b'x', 0o644)],
               ROWS + [('root/absolute', 'symlink', '/tmp/out', 0o777)],
               ROWS + [('root/escaping', 'symlink', '../out', 0o777)],
               ROWS + [('root/hard', 'hardlink', 'root/src/main', 0o644)],
               [('root/absent/file', 'file', b'x', 0o644)]]
        for rows in bad:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                source.inspect(archive(rows), 'root')

    def test_gnu_and_pax_sparse_entries_refuse_before_content_read_or_write(self):
        for sparse_kind in ['gnu', 'pax']:
            output = io.BytesIO()
            with tarfile.open(fileobj=output, mode='w', format=tarfile.PAX_FORMAT) as tar:
                root = tarfile.TarInfo('root')
                root.type = tarfile.DIRTYPE
                tar.addfile(root)
                member = tarfile.TarInfo('root/sparse')
                member.size = 1
                if sparse_kind == 'gnu':
                    member.type = tarfile.GNUTYPE_SPARSE
                else:
                    member.pax_headers = {'GNU.sparse.map': '0,1',
                                          'GNU.sparse.size': '32768',
                                          'GNU.sparse.name': 'root/sparse'}
                tar.addfile(member, io.BytesIO(b'x'))
            with self.subTest(kind=sparse_kind), tempfile.TemporaryDirectory() as parent:
                destination = Path(parent) / 'must-not-exist'
                with patch.object(tarfile.TarFile, 'extractfile',
                                  side_effect=AssertionError('sparse content was read')):
                    with self.assertRaisesRegex(ValueError, 'sparse source entry refused'):
                        source.extract(output.getvalue(), 'root', '0' * 64, destination)
                self.assertFalse(destination.exists())

    def test_aggregate_budget_rejects_before_reading_the_overbudget_file(self):
        data = archive([('root', 'directory', None, 0o755),
                        ('root/one', 'file', b'a' * 16, 0o644),
                        ('root/two', 'file', b'b' * 16, 0o644)])
        read_names = []
        original = tarfile.TarFile.extractfile
        def observed(tar, member):
            read_names.append(member.name)
            return original(tar, member)
        with tempfile.TemporaryDirectory() as parent:
            destination = Path(parent) / 'must-not-exist'
            with patch.object(source, 'MAX_CONTENT', 24, create=True), \
                    patch.object(tarfile.TarFile, 'extractfile', observed):
                with self.assertRaisesRegex(ValueError, 'aggregate source content limit'):
                    source.extract(data, 'root', '0' * 64, destination)
            self.assertEqual(read_names, ['root/one'])
            self.assertFalse(destination.exists())

    def test_compressed_bomb_and_input_size_are_bounded(self):
        old = source.MAX_ARCHIVE, source.MAX_EXPANDED, source.MAX_ENTRIES
        try:
            source.MAX_ARCHIVE = 2048
            source.MAX_EXPANDED = 4096
            with self.assertRaises(ValueError):
                source.inspect(b'x' * 4097, 'root')
            with self.assertRaises(ValueError):
                source.inspect(gzip.compress(b'\0' * 4097), 'root')
            source.MAX_ARCHIVE, source.MAX_EXPANDED = old[:2]
            source.MAX_ENTRIES = 2
            with self.assertRaises(ValueError):
                source.inspect(archive(ROWS), 'root')
        finally:
            source.MAX_ARCHIVE, source.MAX_EXPANDED, source.MAX_ENTRIES = old

    def test_fetch_refuses_without_token_before_network(self):
        ref = 'a' * 40
        with tempfile.TemporaryDirectory() as parent:
            missing = str(Path(parent) / 'missing-token')
            dest = Path(parent) / 'must-not-exist'
            for env in ({'NOEVIA_READ_TOKEN_FILE': missing},
                        {'NOEVIA_READ_TOKEN': '   \t', 'NOEVIA_READ_TOKEN_FILE': missing},
                        {'NOEVIA_READ_TOKEN': 'tok\r\nX-Bad: 1', 'NOEVIA_READ_TOKEN_FILE': missing}):
                with self.subTest(env=env), \
                        patch.dict(os.environ, env, clear=True), \
                        patch.object(source, 'BUILDKIT_SECRET_PATH', missing), \
                        patch.object(urllib.request, 'build_opener',
                                     side_effect=AssertionError('network opener called without token')):
                    with self.assertRaisesRegex(ValueError, 'no GitHub read token'):
                        source.main(['fetch', ref, '0' * 64, str(dest)])
                self.assertFalse(dest.exists())
            proc = subprocess.run(
                [sys.executable, str(Path(__file__).parents[1] / 'verify-native-source.py'),
                 'fetch', ref, '0' * 64, str(dest)],
                env={'PATH': os.environ.get('PATH', ''), 'HOME': parent, 'NOEVIA_READ_TOKEN_FILE': missing},
                capture_output=True, text=True, check=False)
            self.assertNotEqual(proc.returncode, 0)
            self.assertFalse(dest.exists())

    def test_fetch_sends_synthetic_bearer_header_from_env_and_secret_file(self):
        ref = 'b' * 40
        prefix = 'noevia-rs-' + ref
        rows = [(prefix, 'directory', None, 0o755),
                (prefix + '/src', 'directory', None, 0o755),
                (prefix + '/src/main', 'file', b'reviewed source', 0o644)]
        payload = gzip.compress(archive(rows), mtime=0)
        digest, _ = source.inspect(payload, prefix)

        seen = []
        class FakeOpener:
            def open(self, req, timeout=None):
                seen.append((req.full_url, req.get_header('Authorization'), timeout))
                return io.BytesIO(payload)

        with tempfile.TemporaryDirectory() as parent:
            missing = str(Path(parent) / 'missing-token')
            secret_file = Path(parent) / 'gh_read'
            secret_file.write_text('synthetic-secret-token-002\n', encoding='ascii')

            dest_env = Path(parent) / 'from-env'
            with patch.dict(os.environ, {'NOEVIA_READ_TOKEN': 'synthetic-env-token-001',
                                         'NOEVIA_READ_TOKEN_FILE': missing}, clear=True), \
                    patch.object(source, 'BUILDKIT_SECRET_PATH', missing), \
                    patch.object(urllib.request, 'build_opener', return_value=FakeOpener()):
                source.main(['fetch', ref, digest, str(dest_env)])
            self.assertEqual((dest_env / 'src/main').read_bytes(), b'reviewed source')

            dest_secret = Path(parent) / 'from-secret'
            with patch.dict(os.environ, {'NOEVIA_READ_TOKEN_FILE': missing}, clear=True), \
                    patch.object(source, 'BUILDKIT_SECRET_PATH', str(secret_file)), \
                    patch.object(urllib.request, 'build_opener', return_value=FakeOpener()):
                source.main(['fetch', ref, digest, str(dest_secret)])
            self.assertEqual((dest_secret / 'src/main').read_bytes(), b'reviewed source')

        expected_url = 'https://codeload.github.com/sbstndalton/noevia-rs/tar.gz/' + ref
        self.assertEqual(seen, [
            (expected_url, 'Bearer synthetic-env-token-001', 30),
            (expected_url, 'Bearer synthetic-secret-token-002', 30),
        ])

    def test_redirect_handler_strips_authorization_cross_origin_and_refuses_http(self):
        handler = source.SameOriginRedirectHandler()
        req = urllib.request.Request(
            'https://codeload.github.com/sbstndalton/noevia-rs/tar.gz/' + 'c' * 40,
            headers={'Authorization': 'Bearer synthetic-redirect-token'})

        same = handler.redirect_request(
            req, None, 302, 'Found', {},
            'https://codeload.github.com/sbstndalton/noevia-rs/legacy.tar.gz/' + 'c' * 40)
        self.assertEqual(same.get_header('Authorization'), 'Bearer synthetic-redirect-token')

        cross = handler.redirect_request(
            req, None, 302, 'Found', {},
            'https://objects.githubusercontent.com/some/archive.tar.gz')
        self.assertIsNone(cross.get_header('Authorization'))
        self.assertNotIn('Authorization', cross.headers)
        self.assertNotIn('Authorization', cross.unredirected_hdrs)

        with self.assertRaisesRegex(ValueError, 'non-https redirect'):
            handler.redirect_request(
                req, None, 302, 'Found', {},
                'http://codeload.github.com/sbstndalton/noevia-rs/tar.gz/' + 'c' * 40)


if __name__ == '__main__':
    unittest.main()
