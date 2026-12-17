import { dlopen, ptr } from "bun:ffi"
import { closeSync, constants, fstatSync, lstatSync, openSync, opendirSync, readSync } from "node:fs"
import path from "node:path"

interface SourceStat {
  readonly dev: bigint
  readonly ino: bigint
  readonly size: bigint
  readonly modified: bigint
  readonly changed: bigint
}

interface SourceChild {
  readonly name: string
  readonly directory: boolean
  readonly ino?: bigint
}

export interface SnapshotSource {
  stat(): SourceStat
  children(): Iterable<SourceChild>
  open(name: string, directory: boolean): SnapshotSource
  read(buffer: Buffer, offset: number): number
  close(): void
}

const assertChildName = (name: string): void => {
  if (!name || name === "." || name === ".." || /[\\/:\0]/.test(name)) {
    throw new Error("Invalid workspace entry name")
  }
}

const openLinux = (source: string, directory: boolean): SnapshotSource => {
  const expected = lstatSync(source, { bigint: true })
  if (!(directory ? expected.isDirectory() : expected.isFile())) throw new Error("Unsupported workspace entry")
  const fd = openSync(source, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK |
    (directory ? constants.O_DIRECTORY : 0))
  try {
    const opened = fstatSync(fd, { bigint: true })
    if (expected.dev !== opened.dev || expected.ino !== opened.ino ||
      !(directory ? opened.isDirectory() : opened.isFile())) {
      throw new Error("Workspace entry changed before opening")
    }
  } catch (error: unknown) {
    closeSync(fd)
    throw error
  }
  const anchor = `/proc/self/fd/${fd}`
  return {
    stat() {
      const stat = fstatSync(fd, { bigint: true })
      return { ...stat, modified: stat.mtimeNs, changed: stat.ctimeNs }
    },
    *children() {
      const dir = opendirSync(anchor)
      try {
        for (let entry = dir.readSync(); entry !== null; entry = dir.readSync()) {
          if (!entry.isDirectory() && !entry.isFile()) throw new Error("Unsupported workspace entry")
          yield { name: entry.name, directory: entry.isDirectory() }
        }
      } finally {
        dir.closeSync()
      }
    },
    open(name, isDirectory) {
      assertChildName(name)
      return openLinux(`${anchor}/${name}`, isDirectory)
    },
    read: (buffer, offset) => readSync(fd, buffer, offset, buffer.length - offset, offset),
    close: () => closeSync(fd),
  }
}

const FILE_READ = 0x120089 // FILE_GENERIC_READ
const SHARE_READ_WRITE = 3
const SHARE_ALL = 7
const REPARSE_POINT = 0x400
const DIRECTORY = 0x10

const loadWindows = () => {
  const kernel = dlopen("kernel32.dll", {
    CreateFileW: { args: ["ptr", "u32", "u32", "ptr", "u32", "u32", "u64"], returns: "u64" },
    CloseHandle: { args: ["u64"], returns: "i32" },
    GetFileInformationByHandle: { args: ["u64", "ptr"], returns: "i32" },
    GetFileInformationByHandleEx: { args: ["u64", "i32", "ptr", "u32"], returns: "i32" },
    GetLastError: { args: [], returns: "u32" },
    ReadFile: { args: ["u64", "ptr", "u32", "ptr", "ptr"], returns: "i32" },
  })
  const nt = dlopen("ntdll.dll", {
    NtOpenFile: { args: ["ptr", "u32", "ptr", "ptr", "u32", "u32"], returns: "i32" },
  })
  return { ...kernel.symbols, ...nt.symbols }
}
type WindowsApi = ReturnType<typeof loadWindows>
let windowsApi: WindowsApi | undefined

const windowsEntry = (api: WindowsApi, handle: bigint, directory: boolean): SnapshotSource & { readonly handle: bigint } => {
  const fail = (operation: string): never => {
    throw new Error(`Workspace ${operation} failed (Windows error ${api.GetLastError()})`)
  }
  const stat = (): SourceStat => {
    const info = Buffer.alloc(52) // BY_HANDLE_FILE_INFORMATION
    if (!api.GetFileInformationByHandle(handle, info)) fail("identity check")
    const attributes = info.readUInt32LE(0)
    if ((attributes & REPARSE_POINT) || Boolean(attributes & DIRECTORY) !== directory) {
      throw new Error("Workspace entry must be physical and match its expected type")
    }
    const basic = Buffer.alloc(40) // FILE_BASIC_INFO
    if (!api.GetFileInformationByHandleEx(handle, 0, basic, basic.length)) fail("metadata check")
    return {
      dev: BigInt(info.readUInt32LE(28)),
      ino: (BigInt(info.readUInt32LE(44)) << 32n) | BigInt(info.readUInt32LE(48)),
      size: (BigInt(info.readUInt32LE(32)) << 32n) | BigInt(info.readUInt32LE(36)),
      modified: basic.readBigInt64LE(16),
      changed: basic.readBigInt64LE(24),
    }
  }
  try {
    if (stat().ino === 0n) throw new Error("Workspace filesystem did not return a file identity")
  } catch (error: unknown) {
    api.CloseHandle(handle)
    throw error
  }
  return {
    handle,
    stat,
    *children() {
      const buffer = Buffer.alloc(32 * 1024)
      // FileIdBothDirectoryRestartInfo starts a new cursor on this handle.
      for (let kind = 11; ; kind = 10) {
        if (!api.GetFileInformationByHandleEx(handle, kind, buffer, buffer.length)) {
          if (api.GetLastError() === 18) return // ERROR_NO_MORE_FILES
          fail("directory enumeration")
        }
        // FILE_ID_BOTH_DIR_INFO records contain a relative name and file ID.
        for (let offset = 0; ; ) {
          const next = buffer.readUInt32LE(offset)
          const attributes = buffer.readUInt32LE(offset + 56)
          const length = buffer.readUInt32LE(offset + 60)
          if (length === 0 || length % 2 || offset + 104 + length > buffer.length ||
            (next && (next < 104 + length || offset + next + 104 > buffer.length))) {
            throw new Error("Invalid workspace directory record")
          }
          const name = buffer.toString("utf16le", offset + 104, offset + 104 + length)
          if (name !== "." && name !== "..") {
            if (attributes & REPARSE_POINT) throw new Error("Workspace reparse point rejected")
            yield { name, directory: Boolean(attributes & DIRECTORY), ino: buffer.readBigUInt64LE(offset + 96) }
          }
          if (!next) break
          offset += next
        }
      }
    },
    open(name, isDirectory) {
      return openWindowsChild(api, handle, name, isDirectory, SHARE_READ_WRITE)
    },
    read(buffer, offset) {
      const chunk = buffer.subarray(offset)
      const count = Buffer.alloc(4)
      if (!api.ReadFile(handle, chunk, chunk.length, count, null)) fail("file read")
      return count.readUInt32LE()
    },
    close: () => { api.CloseHandle(handle) },
  }
}

const openWindowsChild = (
  api: WindowsApi, parent: bigint, name: string, directory: boolean, share: number, access = FILE_READ,
) => {
  assertChildName(name)
  if (/[ .]$|[<>"|?*]|^(?:con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])(?: *\.|$)/i.test(name)) {
    throw new Error("Workspace entry name cannot be represented safely in a Windows snapshot")
  }
  const utf16 = Buffer.from(`${name}\0`, "utf16le")
  const unicode = Buffer.alloc(16) // UNICODE_STRING (64-bit Windows)
  unicode.writeUInt16LE(utf16.length - 2)
  unicode.writeUInt16LE(utf16.length, 2)
  unicode.writeBigUInt64LE(BigInt(ptr(utf16)), 8)
  const attrs = Buffer.alloc(48) // OBJECT_ATTRIBUTES (64-bit Windows)
  attrs.writeUInt32LE(attrs.length)
  attrs.writeBigUInt64LE(parent, 8)
  attrs.writeBigUInt64LE(BigInt(ptr(unicode)), 16)
  attrs.writeUInt32LE(0x1040, 24) // OBJ_DONT_REPARSE | OBJ_CASE_INSENSITIVE
  const result = Buffer.alloc(8)
  const status = api.NtOpenFile(result, access, attrs, Buffer.alloc(16), share,
    0x200020 | (directory ? 1 : 0x40)) // FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | type
  if (status !== 0) throw new Error(`Workspace entry open failed for ${name} (NTSTATUS ${(status >>> 0).toString(16)})`)
  return windowsEntry(api, result.readBigUInt64LE(), directory)
}

export const openSnapshotRoot = (absolutePath: string, pin = false): SnapshotSource => {
  const { root } = path.parse(absolutePath)
  const components = absolutePath.slice(root.length).split(path.sep).filter(Boolean)
  if (process.platform === "win32" && /^[A-Za-z]:\\$/.test(root) && process.arch !== "ia32") {
    const api = windowsApi ??= loadWindows()
    // Open an unqualified volume root, then resolve each component relative to its parent handle.
    const handle = api.CreateFileW(Buffer.from(`${root}\0`, "utf16le"), FILE_READ, SHARE_ALL, null, 3,
      0x02200000, 0n) // OPEN_EXISTING, BACKUP_SEMANTICS | OPEN_REPARSE_POINT
    if (handle === 0xffffffffffffffffn) throw new Error("Workspace volume could not be opened")
    let opened = windowsEntry(api, handle, true)
    try {
      for (const [index, name] of components.entries()) {
        const ancestor = index < components.length - 1
        const child = openWindowsChild(api, opened.handle, name, true,
          pin || ancestor ? SHARE_ALL : SHARE_READ_WRITE,
          ancestor ? 0x1000a0 : FILE_READ) // SYNCHRONIZE | FILE_READ_ATTRIBUTES | FILE_TRAVERSE
        opened.close()
        opened = child
      }
      return opened
    } catch (error: unknown) {
      opened.close()
      throw error
    }
  }
  if (process.platform === "linux") {
    let opened = openLinux(root, true)
    try {
      for (const name of components) {
        const child = opened.open(name, true)
        opened.close()
        opened = child
      }
      return opened
    } catch (error: unknown) {
      opened.close()
      throw error
    }
  }
  throw new Error("Handle-relative workspace access is unavailable on this filesystem or platform")
}
