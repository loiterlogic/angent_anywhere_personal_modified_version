export const SPRING_SNAPPY = {
  type: 'spring' as const,
  stiffness: 500,
  damping: 36,
  mass: 0.72,
};

export const SPRING_NAVIGATION = {
  type: 'spring' as const,
  stiffness: 390,
  damping: 34,
  mass: 0.85,
};

export const SPRING_SHEET = {
  type: 'spring' as const,
  stiffness: 420,
  damping: 36,
  mass: 0.8,
};

export const SPRING_ACCORDION = {
  duration: 0.24,
  ease: [0.16, 1, 0.3, 1] as const,
};
