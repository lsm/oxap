
export interface OxapLogger {
  debug(message: string, context?: Record<string, unknown>): void;
  info(message: string, context?: Record<string, unknown>): void;
  warn(message: string, context?: Record<string, unknown>): void;
  error(message: string, context?: Record<string, unknown>): void;
}

const noopLogger: OxapLogger = {
  debug() {},
  info() {},
  warn() {},
  error() {},
};

export function getNoopLogger(): OxapLogger {
  return noopLogger;
}

export function isNoopLogger(logger: OxapLogger): boolean {
  return logger === noopLogger;
}
