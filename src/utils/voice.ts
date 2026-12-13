import { ipc } from "../services/ipc";

/** Проигрывает голосовую заметку (WAV из папки острова). */
export async function playVoice(name: string) {
  const url = await ipc.voiceData(name);
  await new Audio(url).play();
}
