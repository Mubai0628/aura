import { createRequire } from 'node:module';
import { join } from 'node:path';
import { parentPort, workerData } from 'node:worker_threads';
import { SAMPLE_RATE } from '../../shared/speech.js';
import { segments } from './segments.js';

interface Stream {
  acceptWaveform(rate: number, samples: Float32Array): void;
  free(): void;
}
interface Recognizer {
  createStream(): Stream;
  decode(stream: Stream): void;
  getResult(stream: Stream): { text: string };
}
const { createOfflineRecognizer } = createRequire(import.meta.url)('sherpa-onnx') as {
  createOfflineRecognizer(config: unknown): Recognizer;
};
const dir = workerData as string;
const recognizer = createOfflineRecognizer({
  featConfig: { sampleRate: SAMPLE_RATE, featureDim: 80 },
  modelConfig: {
    senseVoice: {
      model: join(dir, 'model.int8.onnx'),
      language: 'auto',
      useInverseTextNormalization: 1,
    },
    tokens: join(dir, 'tokens.txt'),
    numThreads: 1,
    provider: 'cpu',
    debug: 0,
  },
  decodingMethod: 'greedy_search',
});

parentPort!.on('message', (pcm: Int16Array) => {
  const parts = segments(pcm).map((samples) => {
    const stream = recognizer.createStream();
    try {
      stream.acceptWaveform(SAMPLE_RATE, samples);
      recognizer.decode(stream);
      return recognizer
        .getResult(stream)
        .text.replace(/<\|[^|]*\|>/gu, '')
        .trim();
    } finally {
      stream.free();
    }
  });
  parentPort!.postMessage(parts.filter((part) => /[\p{L}\p{N}]/u.test(part)).join(' '));
});
