// The schemes this build registers (readers.ts `registerReader`). location.ts imports this module,
// so the page and every decode worker, which read every store through it, resolve the same
// schemes. None are registered yet.
export {}
