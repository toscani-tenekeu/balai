import { platform } from './platform.ts'
import { lines, run } from './sys.ts'

/** Names of services that stopped with an error, for the health check. */
export async function failedUnits(): Promise<string[]> {
  if (platform.init === 'openrc') {
    const status = await run(['rc-status', '--servicelist', '--nocolor'])
    return lines(status.stdout)
      .map((line) => line.match(/^(\S+)\s+\[\s*crashed/)?.[1])
      .filter((name): name is string => Boolean(name))
  }
  if (platform.init !== 'systemd') return []
  const result = await run(['systemctl', 'list-units', '--failed', '--no-legend', '--plain', '--no-pager'])
  return lines(result.stdout).map((line) => line.split(/\s+/)[0]!).filter(Boolean)
}
