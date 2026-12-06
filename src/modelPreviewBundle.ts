interface Manifest {
  modelSize: number;
  resources: { uris: string[]; size: number; mime: string }[];
}

export function readModelPreview(bytes: ArrayBuffer) {
  const header = new Uint8Array(bytes, 0, Math.min(4, bytes.byteLength));
  const urls = new Map<string, string>();
  const allocated = new Set<string>();
  const release = () => {
    for (const url of allocated) URL.revokeObjectURL(url);
    allocated.clear();
  };
  if (String.fromCharCode(...header) !== '3DP1') return { model: bytes, urls, release };
  if (bytes.byteLength < 8) throw new Error('プレビューの管理情報が途中で切れています。');

  let offset = 8;
  function read(size: number) {
    if (!Number.isSafeInteger(size) || size < 0 || size > bytes.byteLength - offset) {
      throw new Error('プレビューのファイルサイズが一致しません。');
    }
    const value = new Uint8Array(bytes, offset, size);
    offset += size;
    return value;
  }
  const manifest = JSON.parse(new TextDecoder().decode(read(new DataView(bytes).getUint32(4, true)))) as Manifest;
  const model = read(manifest.modelSize).slice().buffer;
  try {
    for (const resource of manifest.resources) {
      const url = URL.createObjectURL(new Blob([read(resource.size)], { type: resource.mime }));
      allocated.add(url);
      for (const uri of resource.uris) urls.set(uri, url);
    }
    if (offset !== bytes.byteLength) throw new Error('プレビューのファイルサイズが一致しません。');
    return { model, urls, release };
  } catch (error) {
    release();
    throw error;
  }
}
