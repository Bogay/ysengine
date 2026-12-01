// node --test backend/leaderboard: the leaderboard's rules without wrangler.
// dev.e2e.mjs runs the Worker itself under `wrangler dev`.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { generateKeyPairSync, sign, createHmac } from 'node:crypto';
import { boardConfig, checkEntry, cleanName, parseLimit, parseKeys, verifyToken, sameText, bearer, beats, DEFAULTS } from './src/rules.js';

const b64 = (x) => Buffer.from(x).toString('base64url');
const NOW = 1_800_000_000;

test('boards come from BOARDS, with * for the rest', () => {
  const boards = { mash: { max: 500 }, speedrun: { order: 'low' } };
  assert.equal(boardConfig(boards, 'mash').config.max, 500);
  assert.equal(boardConfig(boards, 'mash').config.min, DEFAULTS.min);
  assert.equal(boardConfig(boards, 'speedrun').config.order, 'low');
  assert.equal(boardConfig(boards, 'other').status, 404);
  assert.equal(boardConfig({ ...boards, '*': {} }, 'other').ok, true);
  assert.equal(boardConfig(JSON.stringify(boards), 'mash').config.max, 500, 'a JSON string works too');
  assert.equal(boardConfig(undefined, 'mash').status, 404);
  assert.equal(boardConfig(boards, '../x').status, 404);
  assert.equal(boardConfig({ toString: {} }, 'toString').ok, true, 'own keys only, so no prototype names');
  assert.equal(boardConfig({}, 'constructor').status, 404);
});

test('board settings that make no sense are a server error', () => {
  for (const bad of [{ min: 5, max: 1 }, { max: 1.5 }, { order: 'up' }, { keep: 'some' }, { name_max: 0 }, { rows: '9' }, { per_minute: -1 }]) {
    assert.equal(boardConfig({ b: bad }, 'b').status, 500, JSON.stringify(bad));
  }
  assert.equal(boardConfig('{', 'b').status, 500);
});

test('limit', () => {
  assert.equal(parseLimit(null), 10);
  assert.equal(parseLimit('5'), 5);
  assert.equal(parseLimit('100'), 100);
  for (const bad of ['0', '101', '-1', '1.5', 'x', '1e2', '99999']) assert.equal(parseLimit(bad), null, bad);
});

test('entries', () => {
  const c = { ...DEFAULTS, max: 500 };
  assert.deepEqual(checkEntry({ name: ' ann ', score: 20 }, c).entry, { player: 'name:ann', name: 'ann', score: 20 });
  assert.equal(checkEntry({ name: 'ann', score: 501 }, c).status, 422);
  assert.equal(checkEntry({ name: 'ann', score: -1 }, c).status, 422);
  assert.equal(checkEntry({ name: 'ann', score: 1.5 }, c).status, 400);
  assert.equal(checkEntry({ name: 'ann', score: '20' }, c).status, 400);
  assert.equal(checkEntry({ name: 'ann', score: 2 ** 60 }, c).status, 400);
  assert.equal(checkEntry({ name: '', score: 1 }, c).status, 400);
  assert.equal(checkEntry({ name: '​\u0007 ', score: 1 }, c).status, 400, 'only hidden characters');
  assert.equal(checkEntry({ name: 7, score: 1 }, c).status, 400);
  assert.equal(checkEntry({ name: 'x'.repeat(17), score: 1 }, c).status, 422);
  assert.equal(checkEntry({ name: '名前'.repeat(8), score: 1 }, c).ok, true, '16 characters, not bytes');
  assert.equal(checkEntry([], c).status, 400);
  assert.equal(checkEntry(null, c).status, 400);
  // A login token names the player; the body's name is ignored.
  const e = checkEntry({ name: 'liar', score: 3 }, c, { id: 'github:1', name: 'Real‮ Name that is very long' });
  assert.deepEqual(e.entry, { player: 'id:github:1', name: 'Real Name that i', score: 3 });
  assert.equal(checkEntry({ score: 3 }, c, { id: 'github:1', name: '' }).entry.name, 'github:1');
  assert.equal(cleanName('  a⁦b  ', 16), 'ab');
});

test('order', () => {
  assert.equal(beats('high', 2, 1), true);
  assert.equal(beats('high', 1, 1), false);
  assert.equal(beats('low', 1, 2), true);
});

test('shared key', () => {
  assert.equal(sameText('sesame', 'sesame'), true);
  assert.equal(sameText('sesame', 'sesamE'), false);
  assert.equal(sameText('sesame', 'sesame!'), false);
  assert.equal(bearer('Bearer abc'), 'abc');
  assert.equal(bearer('bearer  abc '), 'abc');
  assert.equal(bearer('Basic abc'), null);
  assert.equal(bearer(null), null);
});

// Tokens shaped like src/auth.rs's (gay-engine token new).
const SECRET = 'hs256:0123456789abcdef0123456789abcdef';
const hs = (claims, secret = SECRET.slice(6)) => {
  const body = `${b64(JSON.stringify({ alg: 'HS256', typ: 'JWT' }))}.${b64(JSON.stringify(claims))}`;
  return `${body}.${createHmac('sha256', secret).update(body).digest('base64url')}`;
};
const ed = generateKeyPairSync('ed25519');
const edPublic = `ed25519:${ed.publicKey.export({ format: 'jwk' }).x}`;
const eddsa = (claims, key = ed.privateKey) => {
  const body = `${b64(JSON.stringify({ alg: 'EdDSA', typ: 'JWT' }))}.${b64(JSON.stringify(claims))}`;
  return `${body}.${b64(sign(null, Buffer.from(body), key))}`;
};
const good = { sub: 'github:16890663', name: 'Bogay', exp: NOW + 3600 };

test('keys', async () => {
  assert.equal((await parseKeys(`${SECRET}, ${edPublic}`)).length, 2);
  await assert.rejects(parseKeys('hs256:short'), /32 characters/);
  await assert.rejects(parseKeys('ed25519:abc'), /32 bytes/);
  await assert.rejects(parseKeys('ed25519-secret:abc'), /public/);
  await assert.rejects(parseKeys('rsa:x'), /looks like/);
  await assert.rejects(parseKeys(' '), /no keys/);
});

test('login tokens', async () => {
  const keys = await parseKeys(`${SECRET} ${edPublic}`);
  assert.deepEqual((await verifyToken(hs(good), keys, NOW)).account, { id: 'github:16890663', name: 'Bogay' });
  assert.deepEqual((await verifyToken(eddsa(good), keys, NOW)).account, { id: 'github:16890663', name: 'Bogay' });
  const why = async (t, opts) => (await verifyToken(t, keys, NOW, opts)).error;
  assert.match(await why(hs(good, 'another-secret-another-secret-123')), /not signed/);
  assert.match(await why(eddsa(good, generateKeyPairSync('ed25519').privateKey)), /not signed/);
  assert.match(await why('a.b'), /not a JWT/);
  assert.match(await why('!!.!!.!!'), /not a JWT/);
  assert.match(await why(hs({ ...good, exp: undefined })), /no expiry/);
  assert.match(await why(hs({ ...good, exp: NOW - 61 })), /expired/);
  assert.equal((await verifyToken(hs({ ...good, exp: NOW - 59 }), keys, NOW)).ok, true, 'a minute of leeway');
  assert.match(await why(hs({ ...good, nbf: NOW + 120 })), /not valid yet/);
  assert.match(await why(hs({ ...good, sub: ' ' })), /no account/);
  assert.match(await why(hs({ ...good, sub: 'x'.repeat(129) })), /too long/);
  assert.match(await why(hs(good), { issuer: 'me' }), /iss/);
  assert.equal((await verifyToken(hs({ ...good, iss: 'me', aud: ['a', 'b'] }), keys, NOW, { issuer: 'me', audience: 'b' })).ok, true);
  assert.match(await why(hs({ ...good, aud: 'a' }), { audience: 'b' }), /aud/);
  // alg "none" and an HS256 token signed with the Ed25519 public key are refused.
  const none = `${b64(JSON.stringify({ alg: 'none' }))}.${b64(JSON.stringify(good))}.`;
  assert.match(await why(none), /not signed/);
  assert.match(await why(hs(good, edPublic.slice(8))), /not signed/);
  // An EdDSA token with a signature of the wrong length is refused, not a crash.
  const [h, c] = eddsa(good).split('.');
  assert.match(await why(`${h}.${c}.AAAA`), /not signed/);
  assert.match(await why(`${h}.${c}.`), /not signed/);
});
