// The tests run where a timer exists; the mod's own types name no host globals.
declare function setTimeout(run: (value?: unknown) => void, ms?: number): unknown
