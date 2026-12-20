CREATE TABLE codes (
    id INT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    code CHAR(10) NOT NULL,
    iso2 CHAR(2),
    description VARCHAR(500)
);
