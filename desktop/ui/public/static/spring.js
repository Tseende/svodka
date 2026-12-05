function advanceSpring(spring, dt) {
    const { stiffness, damping, target } = spring;
    for (let step = 0; step < 4; step += 1) {
        const interval = dt / 4;
        spring.velocity += (stiffness * (target - spring.value) - damping * spring.velocity) * interval;
        spring.value += spring.velocity * interval;
    }
    const settled = Math.abs(spring.value - target) < spring.precision
        && Math.abs(spring.velocity) < spring.precision * 10;
    if (settled) {
        spring.value = target;
        spring.velocity = 0;
    }
    return settled;
}
