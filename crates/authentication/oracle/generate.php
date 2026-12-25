<?php

/*
 * Records the codes and links of TYPO3's Totp class and the QR codes TotpProvider makes of the links.
 *
 * Usage: Build/Scripts/rustOracle.sh authentication
 */

use BaconQrCode\Renderer\Image\SvgImageBackEnd;
use BaconQrCode\Renderer\ImageRenderer;
use BaconQrCode\Renderer\RendererStyle\RendererStyle;
use BaconQrCode\Writer;
use TYPO3\CMS\Core\Authentication\Mfa\Provider\Totp;

require dirname(__DIR__, 3) . '/vendor/autoload.php';

$secrets = [
    'KRMVATZTJFZUC53FONXW2ZJB', 'GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ', 'JBSWY3DPEHPK3PXP', 'MFRA====', 'MFRGG===', 'MFRGGZA=', 'ME======', '',
    'MFRGG', 'ABCDEFG1', 'krmvatzt', 'MF=GG===', 'MFRGGZD=', '========', 'M=======', 'MFR=====', 'MFRGGZ==', "MFRGG\n==", 'MB======',
];
$codes = [];
foreach ($secrets as $secret) {
    foreach ([0, 1, 37037036, 37037037, 41152263, 66666666, 59960000, 2147483648, 1099511627776] as $counter) {
        try {
            $codes[] = [$secret, $counter, (new Totp($secret))->generateTotp($counter)];
        } catch (\Throwable $error) {
            $codes[] = [$secret, $counter, ['class' => $error::class, 'message' => $error->getMessage()]];
            break;
        }
    }
}
$urls = [];
foreach ([
    ['TYPO3', ''], ['TYPO3', 'editor@example.com'], ['Rust & "Oracle"', 'jürgen'], ['a:b/c?d=e', 'x y+z%20'], ['', 'user'], ['日本語 ~-_.', 'ü'], ['0', '0'],
] as [$issuer, $account]) {
    $urls[] = [$issuer, $account, (new Totp('KRMVATZTJFZUC53FONXW2ZJB'))->getTotpAuthUrl($issuer, $account)];
}
$image = static fn(string $content): string => (new Writer(new ImageRenderer(new RendererStyle(225, 4), new SvgImageBackEnd())))->writeString($content);
$images = [];
// The lengths around the capacities of the versions, and different masks
foreach ([1, 17, 18, 32, 33, 53, 54, 78, 79, 106, 107, 134, 135, 154, 155, 192, 193, 230, 231, 271, 272, 321, 400] as $length) {
    $content = substr(str_repeat('otpauth://totp/x?secret=' . $length . '&', 40), 0, $length);
    $images[] = [$content, $image($content)];
}
for ($i = 0; $i < 60; $i++) {
    $content = 'otpauth://totp/Site%20' . $i . '%3Auser' . $i . '%40example.com?secret=' . strtr(strtoupper(substr(sha1((string)$i), 0, 32)), '0189', 'WXYZ') . '&issuer=Site%20' . $i;
    $images[] = [$content, $image($content)];
}
file_put_contents($argv[1], json_encode(['codes' => $codes, 'urls' => $urls, 'images' => $images], JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRETTY_PRINT) . "\n");
