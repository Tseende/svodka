const DEFAULT_CALL_PARTICIPANTS = 2;
const MAX_CALL_PARTICIPANTS = 10;

const callParticipants = document.getElementById('callParticipants');
const callParticipantStepper = initCallParticipantStepper(callParticipants);

function getCallParticipantCount() {
    return callParticipantStepper.value;
}

function resetCallParticipantCount() {
    callParticipantStepper.reset();
}

function initCallParticipantStepper(fieldset) {
    const minus = fieldset.querySelector('#fewerParticipants');
    const plus = fieldset.querySelector('#moreParticipants');
    const number = fieldset.querySelector('.participant-stepper-value');
    const current = fieldset.querySelector('#currentParticipantNumber');
    const previous = fieldset.querySelector('#previousParticipantNumber');
    const status = fieldset.querySelector('#callParticipantCount');
    const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
    const makeSpring = (stiffness, damping, precision) => ({
        stiffness, damping, precision, value: 0, target: 0, velocity: 0,
    });
    // Number Stepper uses spring-soft for the digits and separate springs at the limits.
    const roll = makeSpring(260, 24, 0.001);
    const minusKick = makeSpring(600, 14, 0.01);
    const plusKick = makeSpring(600, 14, 0.01);
    const nudge = makeSpring(500, 16, 0.01);
    const springs = [roll, minusKick, plusKick, nudge];
    let value = DEFAULT_CALL_PARTICIPANTS;
    let direction = 1;
    let frame = null;
    let lastFrame;

    function render() {
        current.style.transform = `translateY(${direction * roll.value * 100}%)`;
        current.style.opacity = Math.max(0, 1 - Math.abs(roll.value));
        previous.style.transform = `translateY(${direction * (roll.value - 1) * 100}%)`;
        previous.style.opacity = Math.max(0, Math.min(1, roll.value));
        minus.style.transform = `translateX(${minusKick.value * 0.06}px)`;
        plus.style.transform = `translateX(${plusKick.value * 0.06}px)`;
        number.style.transform = `translateX(${nudge.value * 0.04}px)`;
    }

    function animate(now) {
        const dt = Math.max(0, Math.min((now - lastFrame) / 1000, 1 / 30));
        lastFrame = now;
        const settled = springs.map(spring => advanceSpring(spring, dt)).every(Boolean);
        render();
        frame = settled ? null : requestAnimationFrame(animate);
    }

    function finishMotion() {
        if (frame !== null) cancelAnimationFrame(frame);
        frame = null;
        for (const spring of springs) {
            spring.value = 0;
            spring.velocity = 0;
        }
        render();
    }

    function showValue(next) {
        previous.textContent = current.textContent;
        value = next;
        current.textContent = value === MAX_CALL_PARTICIPANTS ? `${value}+` : String(value);
        status.textContent = value === MAX_CALL_PARTICIPANTS ? `${value} или больше` : String(value);
        minus.setAttribute('aria-disabled', String(value === DEFAULT_CALL_PARTICIPANTS));
        plus.setAttribute('aria-disabled', String(value === MAX_CALL_PARTICIPANTS));
    }

    function change(delta) {
        if (fieldset.disabled) return;
        const next = value + delta;
        if (next < DEFAULT_CALL_PARTICIPANTS || next > MAX_CALL_PARTICIPANTS) {
            const kick = delta < 0 ? minusKick : plusKick;
            kick.velocity = 300 * delta;
            nudge.velocity = 160 * delta;
        } else {
            showValue(next);
            direction = delta;
            roll.value = 1;
            roll.velocity = 0;
        }

        if (reducedMotion.matches) {
            finishMotion();
            return;
        }
        render();
        if (frame === null) {
            lastFrame = performance.now();
            frame = requestAnimationFrame(animate);
        }
    }

    minus.addEventListener('click', () => change(-1));
    plus.addEventListener('click', () => change(1));
    reducedMotion.addEventListener('change', finishMotion);
    return {
        get value() { return value; },
        reset() {
            if (value !== DEFAULT_CALL_PARTICIPANTS) showValue(DEFAULT_CALL_PARTICIPANTS);
            finishMotion();
        },
    };
}
