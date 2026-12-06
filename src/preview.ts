import { api } from './api';

export interface PreviewLease { url: string; release: () => void }

class PreviewPool {
  private active = 0;
  private waiting: (() => void)[] = [];

  constructor(private readonly limit: number) {}

  private async acquire(signal: AbortSignal) {
    signal.throwIfAborted();
    if (this.active < this.limit) {
      this.active += 1;
      return;
    }

    await new Promise<void>((resolve, reject) => {
      const next = () => {
        signal.removeEventListener('abort', cancel);
        resolve();
      };
      const cancel = () => {
        this.waiting = this.waiting.filter((queued) => queued !== next);
        reject(signal.reason);
      };
      this.waiting.push(next);
      signal.addEventListener('abort', cancel, { once: true });
    });
  }

  private releaseSlot() {
    const next = this.waiting.shift();
    if (next) next();
    else this.active -= 1;
  }

  async load(key: string, signal: AbortSignal, decode: boolean): Promise<PreviewLease> {
    await this.acquire(signal);
    let url: string | null = null;
    let released = false;
    const release = () => {
      if (released) return;
      released = true;
      if (url) URL.revokeObjectURL(url);
      this.releaseSlot();
    };

    try {
      signal.throwIfAborted();
      const { mime, bytes } = await api.preview(key);
      signal.throwIfAborted();
      url = URL.createObjectURL(new Blob([bytes], { type: mime }));
      if (decode) {
        const image = new Image();
        image.src = url;
        await image.decode();
        signal.throwIfAborted();
      } else {
        // Posters remain attached only as long as the virtual row remains mounted.
        this.releaseSlot();
        return { url, release: () => URL.revokeObjectURL(url!) };
      }
      return { url, release };
    } catch (error) {
      release();
      throw error;
    }
  }
}

export const posters = new PreviewPool(6);
export const sheets = new PreviewPool(4);
