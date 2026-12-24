<?php

/*
 * Records what the transports of TYPO3's TransportFactory say to a mail server and which errors its
 * replies cause. The server answers each command with the next reply; null closes the connection.
 *
 * Usage: Build/Scripts/rustOracle.sh mail smtp
 */

use Psr\Log\LoggerInterface;
use Psr\Log\NullLogger;
use Symfony\Component\Mime\Address;
use Symfony\Component\Mime\Email;
use Symfony\Contracts\EventDispatcher\EventDispatcherInterface;
use TYPO3\CMS\Core\Log\LogManagerInterface;
use TYPO3\CMS\Core\Mail\TransportFactory;
use TYPO3\CMS\Core\Resource\Security\FileNameValidator;

require dirname(__DIR__, 3) . '/vendor/autoload.php';
date_default_timezone_set('UTC');

if ($argv[1] === 'server') {
    $server = stream_socket_server('tcp://127.0.0.1:0');
    echo substr(strrchr(stream_socket_get_name($server, false), ':'), 1) . "\n";
    $client = stream_socket_accept($server, 10);
    $received = [];
    $end = "\n";
    foreach (json_decode($argv[2], true) as $i => $reply) {
        if ($i > 0) {
            $command = '';
            while (!str_ends_with($command, $end) && ($line = fgets($client)) !== false) {
                $command .= $line;
            }
            if ($command === '') {
                break;
            }
            $received[] = $command;
        }
        if ($reply === null) {
            break;
        }
        fwrite($client, $reply);
        $end = str_starts_with($reply, '354') ? "\r\n.\r\n" : "\n";
    }
    fclose($client);
    file_put_contents($argv[3], json_encode($received, JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE));
    exit;
}

$factory = new TransportFactory(
    new class () implements EventDispatcherInterface {
        public function dispatch(object $event, ?string $eventName = null): object
        {
            return $event;
        }
    },
    new class () implements LogManagerInterface {
        public function getLogger(string $name = ''): LoggerInterface
        {
            return new NullLogger();
        }
    },
    new NullLogger(),
    new FileNameValidator('\.(php)$')
);
$email = static function (string $from = 'from@example.com', string $to = 'to@example.com'): Email {
    $email = (new Email())->from(new Address($from, 'Jürgen'), 'second@example.com')->to(new Address($to, 'To'))->cc('cc@example.com')->bcc('bcc@example.com')
        ->date(new DateTimeImmutable('@1733400000'))->subject('Subject')->text(".\n..\n.dot\nend\n.");
    $email->getHeaders()->addIdHeader('Message-ID', 'id@example.com');
    return $email;
};

/** The replies of a server without problems. */
$mail = ["250 sender\r\n", "250 to\r\n", "251 cc\r\n", "252 bcc\r\n", "354 go\r\n", "250 2.0.0 Ok: queued as ABC123\r\n", "221 bye\r\n"];
$greeting = "220 mail.example.com ESMTP\r\n";
$plain = [$greeting, "250-mail.example.com\r\n250 SIZE 1000\r\n"];
$auth = static fn(string $modes): array => [$greeting, "250-mail.example.com\r\n250-SIZE 1000\r\n250 AUTH$modes\r\n"];
$user = ['transport_smtp_username' => 'jane', 'transport_smtp_password' => 'secret pässword'];
$ok = "235 ok\r\n";
$no = "535 5.7.8 wrong\r\n";
$reset = "250 reset\r\n";
$challenge = "334 PDE4OTYuNjk3MTcwOTUyQHBvc3RvZmZpY2UucmVzdG9uLm1jaS5uZXQ+\r\n";
$end = [$reset, "221 bye\r\n"];
$smtp = [
    'without authentication' => [[], [...$plain, ...$mail]],
    'several lines of greeting' => [[], ["220-one\r\n220 two\r\n", ...array_slice($plain, 1), ...$mail]],
    'cram-md5 first' => [$user, [...$auth(' XOAUTH2 PLAIN LOGIN CRAM-MD5'), $challenge, $ok, ...$mail]],
    'cram-md5 with a long password' => [['transport_smtp_password' => str_repeat('long', 20)] + $user, [...$auth(' cram-md5'), $challenge, $ok, ...$mail]],
    'cram-md5 without password' => [['transport_smtp_password' => ''] + $user, [...$auth(' CRAM-MD5'), $challenge, ...$end]],
    'cram-md5 with password 0' => [['transport_smtp_password' => '0'] + $user, [...$auth(' CRAM-MD5'), $challenge, ...$end]],
    'login' => [$user, [...$auth('=LOGIN PLAIN'), "334 VXNlcm5hbWU6\r\n", "334 UGFzc3dvcmQ6\r\n", $ok, ...$mail]],
    'plain' => [$user, [...$auth(' PLAIN'), $ok, ...$mail]],
    'xoauth2' => [$user, [...$auth(' XOAUTH2'), $ok, ...$mail]],
    'the last authenticator works' => [$user, [...$auth(' PLAIN LOGIN CRAM-MD5'), "504 no\r\n", $reset, "334 u\r\n", "334 p\r\n", $no, $reset, $ok, ...$mail]],
    'no authenticator works' => [$user, [...$auth(' PLAIN LOGIN'), $no, $reset, "534 5.7.9 other\r\n", $reset, ...$end]],
    'closed after a refusal' => [$user, [...$auth(' PLAIN LOGIN'), $no, null]],
    'unknown authenticators' => [$user, [...$auth(' GSSAPI NTLM'), ...$end]],
    'no authentication offered' => [$user, [...$plain, ...$mail]],
    'user 0' => [['transport_smtp_username' => '0'], [...$auth(' PLAIN'), ...$mail]],
    'authentication without user' => [[], [...$auth(' PLAIN'), ...$mail]],
    'helo' => [$user, [$greeting, "502 what\r\n", "250 hello\r\n", ...$mail]],
    'no helo' => [[], [$greeting, "502 what\r\n", "503 really\r\n", ...$end]],
    'closed after ehlo' => [[], [$greeting, null]],
    'closed after helo' => [[], [$greeting, "502 what\r\n", null]],
    'refused greeting' => [[], ["554 go away\r\n", ...$end]],
    'empty greeting' => [[], ["\r\n", ...$end]],
    'greeting without code' => [[], ["abc hello\r\n", ...$end]],
    'closed at once' => [[], [null]],
    'refused sender' => [[], [...$plain, "550 5.1.0 no\r\n", ...$end]],
    'refused second recipient' => [[], [...$plain, ...array_slice($mail, 0, 2), "550-5.1.1 no\r\n550 such user\r\n", ...$end]],
    'refused with 421' => [[], [...$plain, $mail[0], "421 closing\r\n", ...$end]],
    'refused data' => [[], [...$plain, ...array_slice($mail, 0, 4), "451 later\r\n", ...$end]],
    'refused content' => [[], [...$plain, ...array_slice($mail, 0, 5), "554 5.7.1 spam\r\n", ...$end]],
    'closed at the sender' => [[], [...$plain, null]],
    'closed after the content' => [[], [...$plain, ...array_slice($mail, 0, 5), null]],
    'starttls refused' => [$user, [$greeting, "250-x\r\n250-AUTH PLAIN\r\n250 STARTTLS\r\n", "454 not now\r\n", "250 x\r\n", ...$end]],
    'starttls with injected reply' => [$user, [$greeting, "250-x\r\n250 STARTTLS\r\n", "220 go\r\n250 injected\r\n", ...$end]],
    'domain' => [['transport_smtp_domain' => 'www.example.com'], [...$plain, ...$mail]],
    'domain IPv4' => [['transport_smtp_domain' => '192.0.2.1'], [...$plain, ...$mail]],
    'domain IPv6' => [['transport_smtp_domain' => '2001:db8::1'], [...$plain, ...$mail]],
    'domain in brackets' => [['transport_smtp_domain' => '[192.0.2.1]'], [...$plain, ...$mail]],
    'domain with line break' => [['transport_smtp_domain' => "a\r\nMAIL FROM:<x>"], []],
    'local part outside of ASCII' => [[], [...$plain, ...$mail], 'from@example.com', 'jürgen@example.com'],
    'local part with SMTPUTF8' => [[], [$greeting, "250-x\r\n250 SMTPUTF8\r\n", ...$mail], 'from@example.com', 'jürgen@example.com'],
    'sender outside of ASCII' => [[], [$greeting, "250-x\r\n250 SMTPUTF8\r\n", ...$mail], 'jürgen@example.com'],
    'dsn' => [['transport' => 'dsn', 'dsn' => 'smtp://jane:p%40ss%3A@SERVER'], [...$auth(' LOGIN'), "334 u\r\n", "334 p\r\n", $ok, ...$mail]],
    'dsn before a class name' => [['transport' => 'Some\\Transport', 'dsn' => 'smtp://SERVER'], [...$plain, ...$mail]],
    'dsn without a user' => [['transport' => 'dsn', 'dsn' => 'smtp://SERVER?local_domain=a.example.com'], [...$plain, ...$mail]],
    'dsn requires tls' => [['transport' => 'dsn', 'dsn' => 'smtp://jane:secret@SERVER?require_tls=1'], [...$auth(' PLAIN'), ...$end]],
    'dsn requires tls, helo' => [['transport' => 'dsn', 'dsn' => 'smtp://SERVER?require_tls=true'], [$greeting, "502 what\r\n", ...$end]],
    'dsn requires tls, starttls refused' => [['transport' => 'dsn', 'dsn' => 'smtp://SERVER?require_tls=on'], [$greeting, "250-x\r\n250 STARTTLS\r\n", "454 no\r\n", ...$end]],
    'dsn without automatic tls' => [['transport' => 'dsn', 'dsn' => 'smtp://SERVER?auto_tls=0'], [$greeting, "250-x\r\n250 STARTTLS\r\n", ...$mail]],
    'dsn with empty options' => [['transport' => 'dsn', 'dsn' => 'smtp://SERVER?auto_tls=&verify_peer=&require_tls='], [$greeting, "250-x\r\n250 STARTTLS\r\n", "454 no\r\n", "250 x\r\n", ...$end]],
];

/** @return array{class: string, code: int, message: string} */
$describe = static fn(Throwable $error): array => ['class' => $error::class, 'code' => $error->getCode(), 'message' => $error->getMessage()];
$conversations = [];
$output = sys_get_temp_dir() . '/received.json';
foreach ($smtp as $name => $case) {
    [$settings, $replies] = $case;
    @unlink($output);
    $process = proc_open([PHP_BINARY, __FILE__, 'server', json_encode($replies, JSON_THROW_ON_ERROR), $output], [1 => ['pipe', 'w']], $pipes);
    $server = '127.0.0.1:' . trim(fgets($pipes[1]));
    $address = static fn(string $text): string => str_replace($server, 'SERVER', $text);
    $configuration = $settings + ['transport' => 'smtp', 'transport_smtp_server' => 'SERVER'];
    $error = null;
    try {
        $transport = $factory->get(array_map(static fn($value) => str_replace('SERVER', $server, $value), $configuration));
        try {
            $transport->send($email(...array_slice($case, 2)));
        } finally {
            unset($transport);
            gc_collect_cycles();
        }
    } catch (Throwable $exception) {
        $error = $describe($exception);
        $error['message'] = $address($error['message']);
        unset($exception);
        gc_collect_cycles();
    }
    if ($replies === []) {
        fclose(stream_socket_client('tcp://' . $server));
    }
    proc_close($process);
    $conversations[$name] = ['settings' => $configuration, 'replies' => $replies, 'addresses' => array_slice($case, 2), 'received' => json_decode(file_get_contents($output), true), 'error' => $error];
}

$directory = sys_get_temp_dir() . '/sendmail';
mkdir($directory);
file_put_contents($directory . '/bs.sh', $interactive = <<<'SH'
printf '220 ready\r\n'
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$1"
  case "$data$line" in
    DATA*) data=1; printf '354 go\r\n' ;;
    1.?) data=; printf '250 ok\r\n' ;;
    1*) ;;
    QUIT*) printf '221 bye\r\n'; exit 1 ;;
    *) printf '250 ok\r\n' ;;
  esac
done
SH);
file_put_contents($directory . '/t.sh', $batch = <<<'SH'
printf '%s\n' "$@" > "$1"
cat >> "$1"
SH);
file_put_contents($directory . '/fail.sh', $failing = <<<'SH'
cat > /dev/null
echo out
echo err >&2
exit 3
SH);
$commands = [];
foreach ([
    'DIRECTORY/bs.sh OUT -bs', 'DIRECTORY/t.sh OUT -t', 'DIRECTORY/t.sh OUT -oi -t', 'DIRECTORY/t.sh OUT -t -i -fsender@example.com', 'DIRECTORY/t.sh OUT', 'DIRECTORY/fail.sh -t',
] as $command) {
    foreach (['to@example.com', "o'neill`id`\$HOME@example.com"] as $to) {
        @unlink($directory . '/out');
        $error = null;
        $real = str_replace(['DIRECTORY', 'OUT'], [$directory, $directory . '/out'], 'sh ' . $command);
        try {
            $transport = $factory->get(['transport' => 'sendmail', 'transport_sendmail_command' => $real]);
            $transport->send($email(to: $to));
            unset($transport);
            gc_collect_cycles();
        } catch (Throwable $exception) {
            $error = $describe($exception);
            $error['message'] = str_replace($directory, 'DIRECTORY', $error['message']);
        }
        $commands[] = ['command' => $command, 'to' => $to, 'received' => str_replace($directory, 'DIRECTORY', (string)@file_get_contents($directory . '/out')), 'error' => $error];
    }
}

$refused = [];
foreach ([
    [], ['transport' => ''], ['transport' => '0'], ['transport' => 'spool'], ['transport' => 'smtp'], ['transport' => 'smtp', 'transport_smtp_server' => ''], ['transport' => 'dsn'], ['transport' => 'dsn', 'dsn' => ''],
    ['transport' => 'dsn', 'dsn' => 'smtp'], ['transport' => 'dsn', 'dsn' => 'smtp://'], ['transport' => 'dsn', 'dsn' => 'smtp:host'], ['transport' => 'dsn', 'dsn' => '//host'],
    ['transport' => 'dsn', 'dsn' => 'null://default'], ['transport' => 'dsn', 'dsn' => 'null://default x'], ['transport' => 'dsn', 'dsn' => 'other(null://default)'], ['transport' => 'dsn', 'dsn' => 'sendmail://default?command=x'],
    ['transport' => 'dsn', 'dsn' => 'sendmail://default'], ['transport' => 'dsn', 'dsn' => 'smtp://host?local_domain=a%0Db'], ['transport' => 'mbox'], ['transport' => 'mbox', 'transport_mbox_file' => 'a.php'],
    ['transport' => 'null', 'dsn' => 'smtp'], ['transport' => 'sendmail', 'transport_sendmail_command' => 'sendmail'],
] as $settings) {
    try {
        $result = $factory->get($settings)::class;
    } catch (Throwable $exception) {
        $result = $describe($exception);
    }
    $refused[] = ['settings' => (object)$settings, 'result' => $result];
}

/** Where a transport connects to: server, port and TLS. */
$targets = [];
foreach ([
    ['transport_smtp_server' => 'localhost'], ['transport_smtp_server' => 'mail.example.com'], ['transport_smtp_server' => 'mail.example.com:'], ['transport_smtp_server' => ' mail.example.com : 587 '],
    ['transport_smtp_server' => 'mail.example.com:465'], ['transport_smtp_server' => 'mail.example.com:0'], ['transport_smtp_server' => 'mail.example.com:x'], ['transport_smtp_server' => 'localhost:0'], ['transport_smtp_server' => ':25'],
    ['transport_smtp_server' => 'mail.example.com:587', 'transport_smtp_encrypt' => true], ['transport_smtp_server' => 'mail.example.com:587', 'transport_smtp_encrypt' => '1'], ['transport_smtp_server' => 'mail.example.com:465', 'transport_smtp_encrypt' => false], ['transport_smtp_server' => 'mail.example.com:587', 'transport_smtp_encrypt' => '0'],
    ['dsn' => 'smtp://mail.example.com'], ['dsn' => 'smtp://localhost'], ['dsn' => 'smtps://mail.example.com'], ['dsn' => 'smtps://localhost:25'], ['dsn' => 'smtp://mail.example.com?auto_tls=0'], ['dsn' => 'smtp://mail.example.com:465'], ['dsn' => 'smtp://mail.example.com:465?auto_tls=false'], ['dsn' => 'smtp://[2001:db8::1]:25'],
    ['dsn' => 'smtps://mail.example.com?auto_tls=0'],
] as $settings) {
    $transport = $factory->get($settings + ['transport' => isset($settings['dsn']) ? 'dsn' : 'smtp']);
    $targets[] = ['settings' => $settings, 'host' => $transport->getStream()->getHost(), 'port' => $transport->getStream()->getPort(), 'tls' => $transport->getStream()->isTLS()];
}

file_put_contents($argv[1], json_encode([
    'conversations' => $conversations, 'scripts' => ['bs.sh' => $interactive, 't.sh' => $batch, 'fail.sh' => $failing], 'sendmail' => $commands, 'factory' => $refused, 'targets' => $targets,
], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT) . "\n");
