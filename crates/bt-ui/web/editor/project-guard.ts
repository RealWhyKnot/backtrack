import { isBoolean, isNull, isNumber, isString, either, list, object, optional, oneOf, tuple, type Guard } from "../shape.ts";
import { isAudioRange } from "./audio-ranges.ts";
import {
  isEase,
  isFormat,
  isRotation,
  isSpeed,
  type AudioEdit,
  type Output,
  type Project,
  type Rect,
  type Span,
  type TextLayer,
  type ZoomKey,
} from "./model.ts";

const isRect: Guard<Rect> = object({ x: isNumber, y: isNumber, w: isNumber, h: isNumber });

const isSpan: Guard<Span> = object({ start: isNumber, end: isNumber });

const isZoomKey: Guard<ZoomKey> = object({ t: isNumber, rect: isRect, ease: isEase });

const isTextLayer: Guard<TextLayer> = object({
  id: isString,
  text: isString,
  font: isString,
  size: isNumber,
  color: isString,
  bold: isBoolean,
  outline: isNumber,
  outline_color: isString,
  shadow: isBoolean,
  align: oneOf("left", "center", "right"),
  x: isNumber,
  y: isNumber,
  start: isNumber,
  end: isNumber,
  fade_in: isNumber,
  fade_out: isNumber,
  subtitle: isBoolean,
});

const isAudioEdit: Guard<AudioEdit> = object({ index: isNumber, volume: isNumber, mute: isBoolean, keep_muted: optional(isBoolean) });

const isOutput: Guard<Output> = object({
  format: isFormat,
  height: either(isNumber, isNull),
  aspect: either(tuple(isNumber, isNumber), isNull),
  fps: either(isNumber, isNull),
  codec: oneOf("h264", "hevc", "av1"),
  quality: oneOf("low", "medium", "high", "ultra"),
  target_mb: either(isNumber, isNull),
  device: oneOf("auto", "gpu", "cpu"),
  path: either(isString, isNull),
});

export const isProject: Guard<Project> = object({
  version: isNumber,
  source: isString,
  trim: isSpan,
  cuts: list(isSpan),
  crop: either(isRect, isNull),
  zoom: list(isZoomKey),
  texts: list(isTextLayer),
  audio: list(isAudioEdit),
  audio_ranges: list(isAudioRange),
  separate_audio: isBoolean,
  fade_in: isNumber,
  fade_out: isNumber,
  output: isOutput,
  splits: list(isNumber),
  speed: isSpeed,
  rotation: isRotation,
  flip_x: isBoolean,
  flip_y: isBoolean,
  markers: list(object({ t: isNumber, label: isString })),
});
