// Game packages made for the browser tests (web/game-packs-delta.test.mjs,
// web/game-pack-delta.e2e.mjs): a `.gay` as gay_archive writes one, signed with
// a key made for the run, and the DID document that lists the key.
import zlib from 'node:zlib';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { treeHash } from './pack-store.js';

export const sha256 = (b) => createHash('sha256').update(b).digest('hex');
export const text = (s) => new TextEncoder().encode(s);

/** Noise: it doesn't deflate. */
export const noise = (seed, n) => {
  let x = (Math.imul(seed, 2654435761) >>> 0) || 1;
  const out = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    x ^= x << 13; x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5; x >>>= 0;
    out[i] = x & 255;
  }
  return out;
};

/** A zip as gay_archive writes a `.gay`: the comment, one top folder, paths
 *  in order, media stored and the rest deflated. */
export function zip(top, entries) {
  const u16 = (n) => Buffer.from(Uint16Array.of(n).buffer);
  const u32 = (n) => Buffer.from(Uint32Array.of(n).buffer);
  const local = [];
  const central = [];
  let at = 0;
  for (const [path, data] of [...entries].sort((a, b) => (a[0] < b[0] ? -1 : 1))) {
    const name = Buffer.from(`${top}/${path}`);
    const stored = /\.(png|ogg|glb)$/.test(path);
    const body = stored ? Buffer.from(data) : zlib.deflateRawSync(data);
    // Version needed, flags, method, time, date, crc, sizes, name length, extra length.
    const common = Buffer.concat([u16(20), u16(0), u16(stored ? 0 : 8), u16(0), u16(33), u32(zlib.crc32(data)), u32(body.length), u32(data.length), u16(name.length), u16(0)]);
    const entry = Buffer.concat([u32(0x04034b50), common, name, body]);
    // Version made by, `common`, comment length, disk, internal and external attributes, offset.
    central.push(Buffer.concat([u32(0x02014b50), u16(20), common, u16(0), u16(0), u16(0), u32(0), u32(at), name]));
    local.push(entry);
    at += entry.length;
  }
  const dir = Buffer.concat(central);
  const comment = Buffer.from('gay-package 1');
  const end = Buffer.concat([u32(0x06054b50), u16(0), u16(0), u16(central.length), u16(central.length), u32(dir.length), u32(at), u16(comment.length), comment]);
  return new Uint8Array(Buffer.concat([...local, dir, end]));
}

// The signer: an Ed25519 key, published as a DID document the page "fetches".
const { publicKey, privateKey } = generateKeyPairSync('ed25519');
const jwk = publicKey.export({ format: 'jwk' });
export const didDoc = (domain) => ({
  id: `did:web:${domain}`,
  verificationMethod: [{ id: `did:web:${domain}#gay-1`, type: 'JsonWebKey2020', controller: `did:web:${domain}`, publicKeyJwk: jwk }],
});

/** A game package of `files` (a Map path -> bytes) signed as `domain/farm`: its zip, hash and files. */
export async function build(files, domain = 'example.org') {
  const hash = await treeHash(files);
  const paths = [...files.keys()].sort();
  const index = `name: farm\nformat: 1\nversion: 1.2.0\nkind: game\nhash: ${hash}\ngame:\n  title: Farm\nfiles:\n`
    + paths.map((p) => `- path: ${p}\n  size: ${files.get(p).length}\n  sha256: ${sha256(files.get(p))}\n`).join('');
  const id = `${domain}/farm`;
  const message = text(`gay-package-signature 1\n${id}\n1.2.0\n${hash}\n`);
  const sig = sign(null, message, privateKey).toString('base64url');
  const signature = JSON.stringify({ format: 1, id, version: '1.2.0', hash, did: `did:web:${domain}`, key: `did:web:${domain}#gay-1`, sig });
  const bytes = zip('farm-1.2.0', [...files, ['.gay/index.yaml', text(index)], ['.gay/signature.json', text(signature)]]);
  return { bytes, hash, files };
}

