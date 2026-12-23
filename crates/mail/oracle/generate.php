<?php

/*
 * Records mails as symfony/mime writes them: headers with folding and encoded words, addresses,
 * and bodies in quoted-printable.
 *
 * Usage: Build/Scripts/rustOracle.sh mail
 */

use Symfony\Component\Mime\Address;
use Symfony\Component\Mime\Email;
use Symfony\Component\Mime\Header\AbstractHeader;

require dirname(__DIR__, 3) . '/vendor/autoload.php';
date_default_timezone_set('UTC');

file_put_contents(dirname(__DIR__) . '/src/phrase_pattern.txt', AbstractHeader::PHRASE_PATTERN);

$texts = [
    '', '0', ' ', 'Simple', 'Two words', 'Jürgen', 'Jürgen Müller', 'von Jürgen zu Müller', 'ä  ö', "ä \t ö", ' führend', 'ü ', 'Müller, Jürgen', 'Müller <Dr.>',
    'Smith, John', 'John "JJ" Smith', 'back\\slash', 'John (Johnny) Smith', '(comment)', 'a.b', 'a@b', 'semi;colon', "tab\ttab", 'O\'Neill', 'x=?y?=z', '日本語', '日本語のとても長い名前がここにあります。もっと長い名前がここにあります。',
    str_repeat('word ', 30), str_repeat('wörd ', 30), str_repeat('long', 30), str_repeat('läng', 30), str_repeat('a', 70) . ' ü', '0ä', 'ä0', "a\r\nBcc: evil@example.com", "a\nb", "null\0byte", "del\x7f",
    'Your new password for the site & more', 'Ihr neues Passwort für die Website „Beispiel“ – bitte innerhalb von zwölf Stunden ändern', 'ä?_=ö', 'emoji 😀 text', '[Oracle] ünd', 'a ä b ö c', 'one ö  ö two', "\u{a0}nbsp",
];
$bodies = [
    '', '0', "a\n", "a\r\nb", "a\rb", "trailing \nspace ", "trailing\t\ntab\t", ' ', "\t", "=\n", 'a=b', str_repeat('a', 75), str_repeat('a', 76), str_repeat('a', 77), str_repeat('a', 74) . "ä", str_repeat('a', 73) . 'ä',
    str_repeat('a', 71) . '€', str_repeat('a', 70) . '€', str_repeat('a', 67) . '😀', str_repeat('a', 66) . '😀', str_repeat('ä', 60), str_repeat('=', 40), str_repeat('word ', 40), str_repeat('word ', 14) . "word \n next", str_repeat('a', 74) . " \nb", str_repeat('a', 75) . "\nb",
    "\0\x01\x7f", "\xff\xfe invalid", ".\n..\nFrom me\n", "a\n\nb\n", "a \r\n \r\nb", str_repeat("line €\n", 5), str_repeat('=', 25), str_repeat('=', 26), "\n\r", "\r\r\n",
];
$json = static fn(string $value): array|string => mb_check_encoding($value, 'UTF-8') ? $value : ['hex' => bin2hex($value)];

/** The mail with its random parts and the time replaced. */
$write = static function (Email $email): string {
    $email->date(new DateTimeImmutable('@1733400000'));
    $email->getHeaders()->addIdHeader('Message-ID', 'id@example.com');
    $mail = $email->toString();
    if (preg_match('/boundary=(\S+)/', $mail, $match)) {
        $mail = str_replace($match[1], 'BOUNDARY', $mail);
    }
    return $mail;
};

$cases = [];
foreach ($texts as $text) {
    $email = (new Email())->from(new Address('from@example.com', $text))->to(new Address('to@example.com', $text), new Address('second@example.com'), new Address('third@example.com', $text))
        ->replyTo(new Address('reply@example.com', $text))->subject($text)->text('x');
    $email->getHeaders()->addTextHeader('X-Mailer', 'TYPO3');
    $cases[] = [
        'text' => $text,
        'string' => (new Address('to@example.com', $text))->toString(),
        'mail' => $write($email),
    ];
}
$encoded = [];
foreach ($bodies as $body) {
    $parts = [];
    foreach (['text' => [$body, null], 'html' => [null, $body], 'both' => [$body, '<p>' . $body]] as $name => [$text, $html]) {
        $parts[$name] = $json($write((new Email())->from('from@example.com')->to('to@example.com')->text($text)->html($html)));
    }
    $encoded[] = ['body' => $json($body)] + $parts;
}
$several = $write((new Email())->from(new Address('a@example.com', 'Ä'), 'b@example.com')->to('to@example.com')->cc('cc@example.com')->bcc('bcc@example.com')->text('x'));
$addresses = [];
foreach (['a@example.com', ' a@example.com ', '', 'a', 'a@', '@example.com', "a@example.com\nBcc: b@example.com", 'a b@example.com', 'a@example', 'a.b+c@example.com', '"a b"@example.com', 'a@@example.com', 'a@b@example.com', 'a..b@example.com', 'a@-example.com', 'a@example.com.'] as $address) {
    try {
        $addresses[] = [$address, (new Address($address))->toString()];
    } catch (\Throwable $error) {
        $addresses[] = [$address, ['class' => $error::class, 'message' => $error->getMessage()]];
    }
}
file_put_contents($argv[1], json_encode(['headers' => $cases, 'bodies' => $encoded, 'several' => $several, 'addresses' => $addresses], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT) . "\n");
