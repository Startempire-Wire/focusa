#!/usr/bin/env python3
"""Contract tests for focusa_sms_ingest (iPhone Shortcuts / Mac relay ingest)."""
from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from focusa_sms_ingest import (
    INGEST_SCHEMA,
    find_recent_ingested_otp_candidates,
    ingest_message,
    list_ingested_threads,
    read_ingested_messages,
    sign_envelope,
)


class SmsIngestTests(unittest.TestCase):
    def test_signed_ingest_threads_read_and_otp(self) -> None:
        secret = "test-shared-secret"
        with tempfile.TemporaryDirectory() as tmp:
            ledger = Path(tmp) / "ingest.jsonl"
            env = {
                "schema": INGEST_SCHEMA,
                "provider": "iphone_shortcuts_ingest",
                "sender_handle": "+15559876543",
                "display_name": "Novo",
                "received_at": "2027-01-02T05:00:00Z",
                "body": "Your Novo verification code is 482910.",
            }
            env["hmac_sha256"] = sign_envelope(env, secret)
            res = ingest_message(env, secret=secret, ledger_path=ledger)
            self.assertTrue(res["thread_handle"].startswith("ingest-"))

            threads = list_ingested_threads(10, ledger_path=ledger)
            self.assertEqual(len(threads), 1)
            self.assertEqual(threads[0]["display_name"], "Novo")
            self.assertEqual(threads[0]["provider"], "iphone_shortcuts_ingest")

            msgs = read_ingested_messages(res["thread_handle"], 10, ledger_path=ledger)
            self.assertEqual(len(msgs), 1)
            self.assertIn("482910", msgs[0]["body"])

            otps = find_recent_ingested_otp_candidates(0.0, ledger_path=ledger)
            self.assertEqual(len(otps), 1)

    def test_bad_signature_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ledger = Path(tmp) / "ingest.jsonl"
            env = {
                "schema": INGEST_SCHEMA,
                "provider": "iphone_shortcuts_ingest",
                "sender_handle": "+15559876543",
                "received_at": "2027-01-02T05:00:00Z",
                "body": "Code 111222",
                "hmac_sha256": "deadbeef",
            }
            with self.assertRaises(ValueError):
                ingest_message(env, secret="real-secret", ledger_path=ledger)
            self.assertFalse(ledger.exists())

    def test_unsupported_provider_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            ledger = Path(tmp) / "ingest.jsonl"
            env = {
                "schema": INGEST_SCHEMA,
                "provider": "unknown_sms",
                "sender_handle": "+1555",
                "body": "hello",
            }
            with self.assertRaises(ValueError):
                ingest_message(env, secret="s", ledger_path=ledger, require_signature=False)


if __name__ == "__main__":
    unittest.main(verbosity=0)
    print("SMS INGEST CONTRACT TESTS: OK")
