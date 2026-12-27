"""Offline shell handoff test; fake transport and signature oracle, not signing proof."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

script = Path(__file__).resolve().parents[1] / 'scripts/install-focusa.sh'
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    def executable(name, body):
        path = home / name
        path.write_text('#!/bin/bash\nset -eu\n' + body + '\n')
        path.chmod(0o700)
        return path

    env = dict(HOME=tmp, PATH=tmp + ':' + os.defpath, TMPDIR=tmp)
    def run(*args, **settings):
        return subprocess.run(['bash', script, '--repair', *args], env={**env, **settings},
                              capture_output=True, text=True, timeout=5)

    executable('uname', 'if [[ $1 == -s ]]; then echo Darwin; else echo arm64; fi')
    executable('curl', r"""
if [[ $1 == --help ]]; then exit 0; fi
if [[ ${!#} == */releases/latest ]]; then echo '{"tag_name":"v0.9.222"}'; exit; fi
while [[ $2 != -o ]]; do shift; done
[[ $1 == https://github.com/Startempire-Wire/focusa/releases/download/v0.9.222/* ]]
cp "$HOME/${1##*/}" "$3"
""")
    executable('cosign', r"""
[[ ${REJECT:-0} == 0 ]]
[[ "$*" == *"--certificate-identity https://github.com/Startempire-Wire/focusa/.github/workflows/release.yml@refs/tags/v0.9.222 "* ]]
""")
    binary = executable('focusa-v0.9.222-aarch64-apple-darwin',
                        'echo "$FOCUSA_RELEASE_TAG $*" >> "$HOME/called"')
    for suffix in ['sig', 'pem']:
        (home / ('SHA256SUMS.txt.cosign.' + suffix)).touch()
    (home / 'SHA256SUMS.txt').write_text(hashlib.sha256(binary.read_bytes()).hexdigest() + '  ' + binary.name + '\n')
    assert run().returncode != 0
    (home / '.focusa/bin').mkdir(parents=True)
    executable('.focusa/bin/focusa', 'exit 99')
    (home / '.focusa/.focusa-version').write_text('v0.9.207\n')
    for opt in ['--eval', '--uninstall', '--channel=nightly', '--system-install']:
        assert run(opt).returncode != 0
    assert run('--dry-run').returncode == 0
    assert run(REJECT='1').returncode != 0
    assert not (home / 'called').exists()
    result = run()
    assert result.returncode == 0, result.stderr
    assert (home / 'called').read_text() == 'v0.9.222 upgrade --channel=stable\n'
    binary.write_text('changed')
    assert run().returncode != 0
