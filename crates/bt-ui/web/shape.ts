export type Guard<Value> = (value: unknown) => value is Value;

export type Infer<GuardType> = GuardType extends Guard<infer Value> ? Value : never;

type Shape = Record<string, Guard<unknown>>;

type Fields<Spec extends Shape> = { [Key in keyof Spec]: Infer<Spec[Key]> };

export const isString: Guard<string> = (value): value is string => typeof value === "string";

export const isNumber: Guard<number> = (value): value is number => typeof value === "number";

export const isBoolean: Guard<boolean> = (value): value is boolean => typeof value === "boolean";

export const isNull: Guard<null> = (value): value is null => value === null;

export const isUnknown: Guard<unknown> = (_value): _value is unknown => true;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function optional<Value>(guard: Guard<Value>): Guard<Value | undefined> {
  return (value): value is Value | undefined => value === undefined || guard(value);
}

export function nullable<Value>(guard: Guard<Value>): Guard<Value | null> {
  return (value): value is Value | null => value === null || guard(value);
}

export function maybe<Value>(guard: Guard<Value>): Guard<Value | null | undefined> {
  return (value): value is Value | null | undefined => value === null || value === undefined || guard(value);
}

export function list<Value>(guard: Guard<Value>): Guard<Value[]> {
  return (value): value is Value[] => Array.isArray(value) && value.every((item) => guard(item));
}

export function dict<Value>(guard: Guard<Value>): Guard<Record<string, Value>> {
  return (value): value is Record<string, Value> => isRecord(value) && Object.values(value).every((item) => guard(item));
}

export function oneOf<const Literal extends readonly (string | number | boolean)[]>(...values: Literal): Guard<Literal[number]> {
  return (value): value is Literal[number] => values.some((val) => val === value);
}

export function either<GuardType extends readonly Guard<unknown>[]>(...guards: GuardType): Guard<Infer<GuardType[number]>> {
  return (value): value is Infer<GuardType[number]> => guards.some((guard) => guard(value));
}

export function object<Spec extends Shape>(shape: Spec): Guard<Fields<Spec>> {
  return (value): value is Fields<Spec> => isRecord(value) && Object.entries(shape).every(([key, guard]) => guard(value[key]));
}

export function tuple<GuardType extends readonly Guard<unknown>[]>(...guards: GuardType): Guard<{ [Key in keyof GuardType]: Infer<GuardType[Key]> }> {
  return (value): value is { [Key in keyof GuardType]: Infer<GuardType[Key]> } =>
    Array.isArray(value) && value.length === guards.length && guards.every((guard, index) => guard(value[index]));
}

export class ShapeError extends Error {
  override name = "ShapeError";
}

export function expect<Value>(value: unknown, guard: Guard<Value>, what: string): Value {
  if (!guard(value)) throw new ShapeError(`Backtrack sent ${what} in a shape this page doesn't understand.`);
  return value;
}
