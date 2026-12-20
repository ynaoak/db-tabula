CREATE TABLE rectangles (
    id INT IDENTITY(1,1) NOT NULL,
    width DECIMAL(10, 2) NOT NULL,
    height DECIMAL(10, 2) NOT NULL,
    area AS (width * height) PERSISTED,
    CONSTRAINT pk_rectangles PRIMARY KEY (id)
);
