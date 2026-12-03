import { generateKeyPairSync, sign } from 'node:crypto';

/** One explicitly initiated, prospective ceremony. Never serialize the private key.
 * A native session switch invalidates this handle; no scope or writer is promoted.
 * Keep this handle until authenticated receipt readback succeeds after a lost reply.
 */
export function beginCommissionPossession(manager: { getSessionId(): string }) {
  const sessionId = manager.getSessionId();
  if (!sessionId.trim()) throw new Error('Native session required');
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const exported = publicKey.export({ format: 'jwk' });
  if (!exported.x || exported.crv !== 'Ed25519') throw new Error('Invalid native key');
  return {
    sessionId,
    publicKey: Array.from(Buffer.from(exported.x, 'base64url')),
    proof(challenge: string, purpose: 'accept' | 'readback') {
      if (manager.getSessionId() !== sessionId || !/^focusa:interactive-commission:v1:[a-f0-9]{64}$/.test(challenge)) {
        throw new Error('Wrong native session or challenge');
      }
      const message = purpose === 'readback' ? `focusa:interactive-readback:v1:${challenge}` : challenge;
      return sign(null, Buffer.from(message), privateKey).toString('hex');
    },
  };
}
