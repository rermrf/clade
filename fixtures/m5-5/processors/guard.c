// Trusted PID 1 for the dedicated compiler pool. The compiler runs as a
// different unprivileged UID and cannot send signals to this process.
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static void expire(int sig) { _exit(124); }
static void pulse(int sig, siginfo_t *info, void *context) {
    int seconds = info->si_value.sival_int;
    if (info->si_code == SI_QUEUE && info->si_uid == 1001 &&
        seconds >= 1 && seconds <= 14) alarm(seconds);
}

int main(int argc, char **argv) {
    if (argc != 2 || getuid() != 1001) return 2;
    int seconds = atoi(argv[1]);
    if (getpid() != 1) {
        if (seconds < 1 || seconds > 14) return 2;
        return sigqueue(1, SIGUSR1, (union sigval){.sival_int = seconds}) != 0;
    }
    if (seconds < 1 || seconds > 90) return 2;
    struct sigaction act = {.sa_sigaction = pulse, .sa_flags = SA_SIGINFO};
    sigemptyset(&act.sa_mask);
    if (signal(SIGCHLD, SIG_IGN) == SIG_ERR ||
        signal(SIGALRM, expire) == SIG_ERR ||
        sigaction(SIGUSR1, &act, NULL)) return 2;
    struct timespec end;
    if (clock_gettime(CLOCK_MONOTONIC, &end)) return 2;
    end.tv_sec += seconds;
    alarm(14);
    while (clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &end, NULL)) {}
    return 124;
}
