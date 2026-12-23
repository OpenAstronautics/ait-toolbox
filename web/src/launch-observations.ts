import type { LaunchObservation } from './platform';

export function mergeLaunchObservations(
  previous: readonly LaunchObservation[],
  incoming: readonly LaunchObservation[],
): LaunchObservation[] {
  const latest = new Map(previous.map(observation => [observation.id, observation]));
  for (const observation of incoming) {
    const current = latest.get(observation.id);
    const reportsCompletion = observation.observationId === current?.observationId
      && current.status === 'running' && observation.status !== 'running';
    if (!current || observation.observationId > current.observationId || reportsCompletion) {
      latest.set(observation.id, observation);
    }
  }
  return Array.from(latest.values());
}
